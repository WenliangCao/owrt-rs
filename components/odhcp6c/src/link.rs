//! Device identity, source scope, and carrier changes. Only kernel-originated
//! notifications for this interface can invalidate a transaction.
use crate::config::{Dhcp, InterfaceId};
use crate::encode::Identity;
use crate::ra::Interface;
use crate::wire::at;
use owrt_platform::netifd::interface_query;
use owrt_platform::odhcp6c::Endpoint;
use rustix::net::{
    self, AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType, netlink::SocketAddrNetlink,
};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::net::{Ipv6Addr, SocketAddrV6};
use std::os::fd::OwnedFd;

const ALL_ROUTERS: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 2);
const ALL_RELAYS: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 1, 2);
const FLAGS: SocketFlags = SocketFlags::NONBLOCK.union(SocketFlags::CLOEXEC);
const KERNEL: SocketAddrNetlink = SocketAddrNetlink::new(0, 0);

pub(crate) struct Link {
    pub router: Endpoint,
    pub index: u32,
    pub monitor: OwnedFd,
    state: LinkState,
    iid: Option<[u8; 8]>,
}

#[derive(Default)]
struct LinkState {
    mac: Option<[u8; 6]>,
    ptp: bool,
    carrier: Option<bool>,
}
fn eui(mac: [u8; 6]) -> Option<[u8; 8]> {
    if mac == [0; 6] || mac[0] & 1 != 0 {
        return None;
    }
    Some([mac[0] ^ 2, mac[1], mac[2], 255, 254, mac[3], mac[4], mac[5]])
}
/// Ask the kernel which source it would select, without sending a datagram.
fn local_id(index: u32) -> Option<[u8; 8]> {
    let fd = net::socket_with(AddressFamily::INET6, SocketType::DGRAM, FLAGS, None).ok()?;
    net::connect(&fd, &SocketAddrV6::new(ALL_ROUTERS, 547, 0, index)).ok()?;
    let address = SocketAddrV6::try_from(net::getsockname(&fd).ok()?).ok()?;
    if !address.ip().is_unicast_link_local() {
        return None;
    }
    at(&address.ip().octets(), 8)
}
impl Link {
    pub fn new(device: &str) -> io::Result<Self> {
        let (router, index) = Endpoint::router(device)?;
        let monitor = net::socket_with(AddressFamily::NETLINK, SocketType::DGRAM, FLAGS, None)?;
        net::bind(&monitor, &SocketAddrNetlink::new(0, 1))?; // RTMGRP_LINK
        let hw = interface_query(&router, device, 0x8927)
            .ok()
            .and_then(|r| at(&r, 18));
        let flags = interface_query(&router, device, 0x8913)?;
        let state = LinkState {
            mac: hw.filter(|m| *m != [0; 6]),
            ptp: flags[16] & 0x10 != 0,
            carrier: None,
        };
        let link = Self {
            router,
            index,
            monitor,
            state,
            iid: None,
        };
        link.query()?;
        Ok(link)
    }
    fn query(&self) -> io::Result<()> {
        let mut request = [0; 32];
        request[0] = 32;
        request[4] = 18;
        request[6] = 1;
        request[8] = 1; // RTM_GETLINK, NLM_F_REQUEST
        request[20..24].copy_from_slice(&self.index.to_ne_bytes());
        net::sendto(&self.monitor, &request, SendFlags::empty(), &KERNEL)?;
        Ok(())
    }
    pub fn identity(&self, device: &str, d: &Dhcp) -> Identity {
        let mac = self
            .state
            .mac
            .or_else(|| self.router.fallback_mac())
            .unwrap_or_default();
        let hostname = rustix::system::uname();
        Identity::new(device, d, mac, hostname.nodename().to_str().unwrap_or(""))
    }
    pub fn interface(
        &mut self,
        mode: InterfaceId,
        entropy: &mut impl FnMut() -> io::Result<[u8; 8]>,
    ) -> Option<Interface> {
        if self.iid.is_none() {
            self.iid = match mode {
                InterfaceId::Fixed(id) => Some(id),
                InterfaceId::Random => entropy().ok(),
                InterfaceId::LinkLocal => None,
                InterfaceId::Eui64 => self.state.mac.and_then(eui),
            }
            .or_else(|| local_id(self.index));
        }
        Some(Interface {
            id: self.iid?,
            point_to_point: self.state.ptp,
        })
    }
    pub fn mac(&self) -> Option<[u8; 6]> {
        self.state.mac
    }
    pub fn solicit(&self, buf: &[u8]) -> io::Result<()> {
        net::sendto(
            &self.router,
            buf,
            SendFlags::empty(),
            &SocketAddrV6::new(ALL_ROUTERS, 0, 0, self.index),
        )?;
        Ok(())
    }
    pub fn transmit(
        &self,
        device: &str,
        dhcp: &Endpoint,
        address: Option<Ipv6Addr>,
        buf: &[u8],
    ) -> io::Result<()> {
        let address = address
            .filter(|dst| {
                File::open("/proc/net/if_inet6")
                    .is_ok_and(|f| in_scope(BufReader::new(f), device, *dst))
            })
            .unwrap_or(ALL_RELAYS);
        let scope = if address.is_unicast_link_local() || address.is_multicast() {
            self.index
        } else {
            0
        };
        net::sendto(
            dhcp,
            buf,
            SendFlags::empty(),
            &SocketAddrV6::new(address, 547, 0, scope),
        )?;
        Ok(())
    }
    pub fn changed(&mut self, buf: &mut [u8]) -> io::Result<bool> {
        let mut changed = false;
        for _ in 0..16 {
            match net::recvfrom(&self.monitor, &mut *buf, RecvFlags::TRUNC) {
                Ok((n, reported, Some(peer)))
                    if n == reported
                        && SocketAddrNetlink::try_from(peer.clone())
                            .is_ok_and(|a| a.pid() == 0) =>
                {
                    changed |= self.state.observe(self.index, &buf[..n])?;
                }
                Ok((n, reported, _)) if n != reported => {
                    self.query()?;
                    break;
                }
                Ok(_) => (),
                Err(rustix::io::Errno::AGAIN | rustix::io::Errno::INTR) => break,
                Err(rustix::io::Errno::NOBUFS) => {
                    self.query()?;
                    break;
                }
                Err(e) => return Err(e.into()),
            }
        }
        if changed {
            self.iid = None
        }
        Ok(changed)
    }
}
impl LinkState {
    fn observe(&mut self, index: u32, mut data: &[u8]) -> io::Result<bool> {
        let mut changed = false;
        while data.len() >= 16 {
            let size = u32::from_ne_bytes(data[..4].try_into().expect("netlink header")) as usize;
            if !(16..=data.len()).contains(&size) {
                break;
            }
            let frame = &data[..size];
            data = data.get(size.next_multiple_of(4)..).unwrap_or_default();
            let kind = u16::from_ne_bytes([frame[4], frame[5]]);
            if kind == 2
                && let Some(bytes) = at(frame, 16)
            {
                let code = i32::from_ne_bytes(bytes);
                if code < 0 {
                    return Err(io::Error::from_raw_os_error(code.saturating_neg()));
                }
            }
            if size < 32 || !matches!(kind, 16 | 17) || frame[20..24] != index.to_ne_bytes() {
                continue;
            }
            if kind == 17 {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            let carrier = frame[26] & 1 != 0; // IFF_LOWER_UP
            self.ptp = frame[24] & 0x10 != 0;
            changed |= self
                .carrier
                .replace(carrier)
                .is_some_and(|old| old != carrier);
            let mut attrs = &frame[32..];
            while attrs.len() >= 4 {
                let n = usize::from(u16::from_ne_bytes([attrs[0], attrs[1]]));
                if !(4..=attrs.len()).contains(&n) {
                    break;
                }
                if attrs[2..4] == [1, 0] && n >= 10 {
                    // IFLA_ADDRESS
                    self.mac = at(attrs, 4).filter(|m| *m != [0; 6]);
                }
                attrs = attrs.get(n.next_multiple_of(4)..).unwrap_or_default();
            }
        }
        Ok(changed)
    }
}
fn in_scope(mut input: impl BufRead, device: &str, addr: Ipv6Addr) -> bool {
    let mut line = String::with_capacity(96);
    loop {
        line.clear();
        if !matches!(input.by_ref().take(256).read_line(&mut line), Ok(1..=255)) {
            return false;
        }
        let mut f = line.split_ascii_whitespace();
        let Some(hex) = f.next().filter(|v| v.len() == 32) else {
            continue;
        };
        let Some(flags) = f.nth(3).and_then(|s| u32::from_str_radix(s, 16).ok()) else {
            continue;
        };
        if f.next() != Some(device) || flags & (8 | 32 | 64) != 0 {
            continue;
        }
        let Ok(raw) = u128::from_str_radix(hex, 16) else {
            continue;
        };
        let local = Ipv6Addr::from(raw);
        if local.is_unicast_link_local() == addr.is_unicast_link_local()
            && local.is_unique_local() == addr.is_unique_local()
        {
            return true;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn carrier_order() {
        let mut m = LinkState::default();
        let mut data = [0u8; 44];
        data[0] = 44;
        data[4] = 16;
        data[20] = 3;
        data[32] = 10;
        data[34] = 1;
        data[36..42].copy_from_slice(&[2, 1, 2, 3, 4, 5]);
        assert!(!m.observe(3, &data).unwrap());
        assert_eq!(eui(m.mac.unwrap()), Some([0, 1, 2, 255, 254, 3, 4, 5]));
        data[26] = 1;
        assert!(!m.observe(2, &data).unwrap());
        assert!(m.observe(3, &data).unwrap());
        assert!(!m.observe(3, &data).unwrap());
        let mut down = data;
        down[26] = 0;
        assert!(m.observe(3, &[down, data].concat()).unwrap());
        assert_eq!(m.carrier, Some(true));
        data[4] = 17;
        assert_eq!(
            m.observe(3, &data).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }
    #[test]
    fn source_scope_and_address_flags() {
        let data=b"20010db8000000000000000000000001 03 40 00 20 wan\nfd010000000000000000000000000001 03 40 00 00 wan\nfe800000000000000000000000000001 03 40 20 80 wan\n";
        for (addr, valid) in [("2001:db8::1", false), ("fd00::2", true), ("fe80::2", true)] {
            assert_eq!(in_scope(&data[..], "wan", addr.parse().unwrap()), valid);
        }
        assert!(!in_scope(&data[..], "lan", "fe80::2".parse().unwrap()));
    }
}
