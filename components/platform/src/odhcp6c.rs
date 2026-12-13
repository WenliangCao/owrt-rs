//! Linux-only operations missing from rustix's IPv6 ancillary and signal APIs.
//! All descriptors are owned; callers cannot substitute a Unix socket (and
//! accidentally receive rights) at the IPv6 receive boundary.
use std::io;
use std::net::{Ipv6Addr, SocketAddrV6};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicU8, Ordering};

use crate::signal_pipe::SignalPipe;
use rustix::net::{self, ipproto, sockopt, AddressFamily, SocketFlags, SocketType};

const SOL_SOCKET: i32 = 1;
const IPV6: i32 = 41;
const SIGNAL_STOP: u8 = 1;
const SIGNAL_RESTART: u8 = 2;
const SIGNAL_RENEW: u8 = 4;
const SIGNAL_CHILD: u8 = 8;
static PIPE: SignalPipe = SignalPipe::new(1);
static LATCH: AtomicU8 = AtomicU8::new(0);

extern "C" fn signal(number: i32) {
    let bit = match number {
        10 => SIGNAL_RENEW,
        12 => SIGNAL_RESTART,
        17 => SIGNAL_CHILD,
        _ => SIGNAL_STOP,
    };
    LATCH.fetch_or(bit, Ordering::Relaxed);
    PIPE.wake();
}

/// Install fixed HUP/INT/TERM, USR1/USR2 and CHLD handlers at daemon startup.
/// The returned poll slot remains owned by the process-lifetime wake pipe.
pub fn install_signals() -> io::Result<RawFd> {
    let reader = PIPE.install()?;
    for number in [1, 2, 15, 10, 12, 17] {
        // SAFETY: signal only touches a lock-free atomic and wakes a
        // permanent nonblocking pipe. No allocation, locks or unwinding.
        unsafe { crate::unix::set_signal_handler(number, signal)? };
    }
    Ok(reader)
}

/// Pending events are coalesced, never represented by transient PIDs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Signals {
    pub stop: bool,
    pub restart: bool,
    pub renew: bool,
    pub child: bool,
}
/// Drain before taking the latch: a racing delivery is either included now
/// or leaves a readable byte. A saturated pipe cannot lose a shutdown.
pub fn take_signals() -> Signals {
    PIPE.drain();
    let events = LATCH.swap(0, Ordering::Relaxed);
    Signals {
        stop: events & SIGNAL_STOP != 0,
        restart: events & SIGNAL_RESTART != 0,
        renew: events & SIGNAL_RENEW != 0,
        child: events & SIGNAL_CHILD != 0,
    }
}

#[repr(C)]
struct IfConf {
    length: i32,
    records: *mut [u8; 40],
}
const _: () = {
    assert!(std::mem::size_of::<IfConf>() == 16);
    assert!(std::mem::offset_of!(IfConf, records) == 8);
};
unsafe extern "C" {
    fn setsockopt(fd: i32, level: i32, key: i32, value: *const std::ffi::c_void, len: u32) -> i32;
    fn ioctl(fd: i32, command: std::ffi::c_ulong, ...) -> i32;
}
fn option(fd: &OwnedFd, level: i32, key: i32, value: &[u8]) -> io::Result<()> {
    let len = u32::try_from(value.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    // SAFETY: only fixed options accepting byte strings or native integers
    // are used. The borrowed bytes cover len and live through the synchronous
    // syscall. No ownership or pointer escapes to the kernel.
    if unsafe { setsockopt(fd.as_raw_fd(), level, key, value.as_ptr().cast(), len) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
/// A device-bound nonblocking IPv6 datagram or ICMPv6 socket.
#[derive(Debug)]
pub struct Endpoint(OwnedFd);
impl AsFd for Endpoint {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl AsRawFd for Endpoint {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}
impl Endpoint {
    fn open(device: &str, kind: SocketType, proto: net::Protocol) -> io::Result<Self> {
        if device.is_empty() || device.len() > 15 || device.contains('\0') {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let fd = net::socket_with(
            AddressFamily::INET6,
            kind,
            SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
            Some(proto),
        )?;
        option(&fd, SOL_SOCKET, 25, device.as_bytes())?; // SO_BINDTODEVICE
        option(&fd, IPV6, 49, &1u32.to_ne_bytes())?; // IPV6_RECVPKTINFO
        Ok(Self(fd))
    }
    /// Bind UDP/546, preserving the caller's DSCP and socket priority.
    pub fn dhcp(device: &str, dscp: u8, priority: u8) -> io::Result<Self> {
        if dscp > 63 || priority > 6 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let endpoint = Self::open(device, SocketType::DGRAM, ipproto::UDP)?;
        sockopt::set_ipv6_v6only(&endpoint, true)?;
        sockopt::set_socket_reuseaddr(&endpoint, true)?;
        option(
            &endpoint.0,
            SOL_SOCKET,
            12,
            &u32::from(priority).to_ne_bytes(),
        )?; // SO_PRIORITY
        sockopt::set_ipv6_tclass(&endpoint, u32::from(dscp) << 2)?;
        net::bind(
            &endpoint,
            &SocketAddrV6::new(Ipv6Addr::UNSPECIFIED, 546, 0, 0),
        )?;
        Ok(endpoint)
    }
    /// Join all-nodes on this interface and admit only router advertisements.
    /// No IP packet is sent by this constructor.
    pub fn router(device: &str) -> io::Result<(Self, u32)> {
        let endpoint = Self::open(device, SocketType::RAW, ipproto::ICMPV6)?;
        let index = net::netdevice::name_to_index(&endpoint, device)?;
        let mut filter = [u8::MAX; 32];
        filter[134 / 8] &= !(1 << (134 % 8));
        option(&endpoint.0, 58, 1, &filter)?; // ICMP6_FILTER, little-endian bitset
        option(&endpoint.0, 255, 7, &2u32.to_ne_bytes())?; // IPPROTO_RAW, IPV6_CHECKSUM
        option(&endpoint.0, IPV6, 51, &1u32.to_ne_bytes())?; // IPV6_RECVHOPLIMIT
        sockopt::set_ipv6_multicast_hops(&endpoint, 255)?;
        sockopt::set_ipv6_add_membership(
            &endpoint,
            &Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1),
            index,
        )?;
        Ok((endpoint, index))
    }
    /// Ethernet address used for a DUID-LL on unnumbered/PPP links.
    /// Preserve SIOCGIFCONF order and the upstream 100-entry bound.
    pub fn fallback_mac(&self) -> Option<[u8; 6]> {
        let mut list = [[0u8; 40]; 100];
        let mut query = IfConf {
            length: std::mem::size_of_val(&list) as i32,
            records: list.as_mut_ptr(),
        };
        // SAFETY: fixed SIOCGIFCONF writes only the length and the initialized
        // 4,000-byte ifreq array advertised via ifconf. Both stay exclusively
        // borrowed during this ioctl. LP64 layout is checked by check-abi.
        if unsafe { ioctl(self.as_raw_fd(), 0x8912, &mut query) } < 0 {
            return None;
        }
        let count = usize::try_from(query.length).ok()? / 40;
        list.get(..count)?.iter().find_map(|r| {
            let device = std::ffi::CStr::from_bytes_until_nul(&r[..16])
                .ok()?
                .to_str()
                .ok()?;
            let reply = crate::netifd::interface_query(self, device, 0x8927).ok()?;
            let mac = <&[u8; 6]>::try_from(&reply[18..24]).ok()?;
            (*mac != [0; 6]).then_some(*mac)
        })
    }
    /// Return None for a truncated datagram or absent packet info.
    /// WouldBlock means the nonblocking queue is empty, not an invalid packet.
    pub fn receive(&self, buf: &mut [u8]) -> io::Result<Option<Datagram>> {
        #[repr(align(8))]
        struct Aligned<const N: usize>([u8; N]);
        let mut source = Aligned([0; 28]);
        let mut ancillary = Aligned([0; 64]);
        let from = &mut source.0;
        let control = &mut ancillary.0;
        let Some((length, used)) = crate::ipc::recv_ipv6(self, buf, from, control)? else {
            return Ok(None);
        };
        Ok(metadata(from, &control[..used], length))
    }
}

/// Source and ancillary metadata decoded without casting network bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Datagram {
    pub length: usize,
    pub source: Ipv6Addr,
    pub port: u16,
    pub destination: Ipv6Addr,
    pub interface: u32,
    pub hops: Option<i32>,
}
fn metadata(from: &[u8; 28], mut c: &[u8], length: usize) -> Option<Datagram> {
    if u16::from_ne_bytes([from[0], from[1]]) != 10 {
        return None;
    }
    let mut hops = None;
    let mut pkt = None;
    while c.len() >= 16 {
        let size = usize::from_ne_bytes(c[..8].try_into().ok()?);
        let level = i32::from_ne_bytes(c[8..12].try_into().ok()?);
        let kind = i32::from_ne_bytes(c[12..16].try_into().ok()?);
        let data = c.get(16..size)?;
        match (level, kind, data.len()) {
            (IPV6, 50, 20) => {
                // IPV6_PKTINFO
                let dest = Ipv6Addr::from(<[u8; 16]>::try_from(&data[..16]).ok()?);
                pkt = Some((dest, u32::from_ne_bytes(data[16..].try_into().ok()?)));
            }
            (IPV6, 52, 4) => hops = Some(i32::from_ne_bytes(data.try_into().ok()?)),
            _ => (),
        }
        c = c.get(size.next_multiple_of(8)..).unwrap_or_default();
    }
    let (destination, interface) = pkt?;
    Some(Datagram {
        length,
        source: Ipv6Addr::from(<[u8; 16]>::try_from(&from[8..24]).ok()?),
        port: u16::from_be_bytes([from[2], from[3]]),
        destination,
        interface,
        hops,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ancillary_frames() {
        let mut source = [0; 28];
        source[..2].copy_from_slice(&10u16.to_ne_bytes());
        source[2..4].copy_from_slice(&547u16.to_be_bytes());
        source[23] = 2;
        let mut control = [0; 64];
        control[0] = 36;
        control[8] = 41;
        control[12] = 50;
        control[31] = 1;
        control[32] = 29;
        control[40] = 20;
        control[48] = 41;
        control[52] = 52;
        control[56] = 255;
        let meta = metadata(&source, &control, 111).unwrap();
        assert_eq!((meta.port, meta.interface, meta.hops), (547, 29, Some(255)));
        assert_eq!(meta.destination, Ipv6Addr::LOCALHOST);
        for n in 0..36 {
            assert_eq!(metadata(&source, &control[..n], 111), None)
        }
        control[0] = 0;
        assert_eq!(metadata(&source, &control, 111), None);
    }
    #[test]
    fn saturated_pipe_preserves_all_events() {
        use crate::signal_pipe::tests::{deliver, isolated};
        isolated(|| {
            install_signals().unwrap();
            PIPE.saturate();
            for sig in [10, 12, 17, 1, 2, 15] {
                assert_eq!(crate::unix::with_errno(11, || deliver(sig)).1, 11);
            }
            assert_eq!(
                take_signals(),
                Signals {
                    renew: true,
                    restart: true,
                    child: true,
                    stop: true
                }
            );
            assert_eq!(take_signals(), Signals::default());
        })
    }
}
