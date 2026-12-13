//! Fixed Linux interfaces missing from the safe APIs used by the DHCPv4
//! client. No protocol parsing, policy, or execution of caller callbacks.
use crate::signal_pipe::SignalPipe;
use std::ffi::CStr;
use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};

static PIPE: SignalPipe = SignalPipe::new(0);
static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(number: i32) {
    if number == 15 {
        STOP.store(true, Ordering::SeqCst);
    }
    PIPE.wake_with(number as u8);
}

/// Install fixed USR1, USR2 and TERM handlers. The returned numeric reader
/// is a poll snapshot; both ends remain owned for the life of this process.
/// Errors propagate (an earlier handler may already be installed).
pub fn signals() -> io::Result<RawFd> {
    let reader = PIPE.install()?;
    for number in [10, 12, 15] {
        // SAFETY: the handler touches permanent lock-free atomics and the
        // permanent nonblocking pipe. wake_with preserves the interrupted
        // thread's errno. No allocation, unwind, lock or caller-provided code.
        unsafe { crate::unix::set_signal_handler(number, on_signal)? }
    }
    Ok(reader)
}

/// Even if the nonblocking pipe is full, shutdown must not be lost.
pub fn stopping() -> bool {
    STOP.load(Ordering::SeqCst)
}

unsafe extern "C" {
    fn openlog(ident: *const std::ffi::c_char, option: i32, facility: i32);
    fn setsockopt(
        fd: i32,
        level: i32,
        option: i32,
        bytes: *const std::ffi::c_void,
        size: u32,
    ) -> i32;
    fn bind(fd: i32, addr: *const u8, size: u32) -> i32;
    fn sendto(
        fd: i32,
        data: *const u8,
        count: usize,
        flags: i32,
        addr: *const LinkAddr,
        size: u32,
    ) -> isize;
    fn recvmsg(fd: i32, msg: *mut Message, flags: i32) -> isize;
}

/// Open syslog with the installed client identity, LOG_PID and LOG_DAEMON.
pub fn open_log() {
    // SAFETY: libc retains a static NUL-terminated identifier.
    unsafe { openlog(c"udhcpc".as_ptr(), 1, 3 << 3) }
}

fn checked(result: i32) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Restrict an already-owned UDP socket to one interface. Never clear a
/// binding on bad input; propagate any kernel error before using the socket.
pub fn bind_device(fd: impl AsFd, interface: &CStr) -> io::Result<()> {
    let bytes = interface.to_bytes_with_nul();
    if !(2..=16).contains(&bytes.len()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // SAFETY: fixed SO_BINDTODEVICE synchronously reads exactly the live
    // IFNAMSIZ-bounded byte string, including its terminating NUL.
    checked(unsafe {
        setsockopt(
            fd.as_fd().as_raw_fd(),
            1,
            25,
            bytes.as_ptr().cast(),
            bytes.len() as u32,
        )
    })
}

// LP64 layouts audited against Linux and the Filogic SDK in abi_assert.c.
#[repr(C)]
struct LinkAddr {
    family: u16,
    proto: u16,
    ifindex: i32,
    hatype: u16,
    packet_type: u8,
    halen: u8,
    addr: [u8; 8],
}

#[repr(C)]
struct IoVec {
    base: *mut u8,
    len: usize,
}

#[repr(C)]
struct Message {
    name: *mut u8,
    namelen: u32,
    iov: *mut IoVec,
    iovlen: usize,
    control: *mut u8,
    controllen: usize,
    flags: i32,
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<LinkAddr>() == 20 && offset_of!(LinkAddr, addr) == 12);
    assert!(size_of::<IoVec>() == 16 && size_of::<Message>() == 56);
    assert!(offset_of!(Message, control) == 32 && offset_of!(Message, flags) == 48);
};

/// An IPv4 datagram socket for an interface without an assigned address.
pub struct PacketSocket {
    fd: OwnedFd,
    destination: LinkAddr,
}

impl AsFd for PacketSocket {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

impl PacketSocket {
    /// Bind one positive index before enabling IPv4 reception. Does not
    /// request promiscuous mode or configure the interface.
    pub fn open(index: u32) -> io::Result<Self> {
        use rustix::net::{socket_with, AddressFamily, SocketFlags, SocketType};
        if index == 0 || index > i32::MAX as u32 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let fd = socket_with(
            AddressFamily::PACKET,
            SocketType::DGRAM,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )?;
        let mut addr = LinkAddr {
            family: 17,
            proto: 0x0800u16.to_be(),
            ifindex: index as i32,
            hatype: 0,
            packet_type: 0,
            halen: 0,
            addr: [0; 8],
        };
        let one = 1i32.to_ne_bytes();
        // SAFETY: fixed SOL_PACKET/PACKET_AUXDATA synchronously reads a
        // single initialized int. Unsupported kernels use software checks.
        let _ = unsafe { setsockopt(fd.as_raw_fd(), 263, 8, one.as_ptr().cast(), 4) };
        // SAFETY: the fully initialized LP64 sockaddr_ll is 20 bytes, has
        // no pointers, and no field is retained by the kernel past bind.
        checked(unsafe { bind(fd.as_raw_fd(), std::ptr::from_ref(&addr).cast(), 20) })?;
        addr.halen = 6;
        addr.addr[..6].fill(0xff);
        Ok(Self {
            fd,
            destination: addr,
        })
    }

    /// Write one IPv4 broadcast on this bound interface or return its error.
    pub fn broadcast(&self, packet: &[u8]) -> io::Result<()> {
        // SAFETY: data covers the precise input length; the initialized
        // sockaddr_ll and the descriptor are live for the entire call.
        let n = unsafe {
            sendto(
                self.fd.as_raw_fd(),
                packet.as_ptr(),
                packet.len(),
                0,
                &self.destination,
                20,
            )
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        if n as usize != packet.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(())
    }

    /// Read one datagram and report whether this frame's transport checksum
    /// is still pending hardware/virtual-device completion.
    pub fn receive(&self, output: &mut [u8]) -> io::Result<(usize, bool)> {
        let mut control = [0u64; 5];
        let mut iov = IoVec {
            base: output.as_mut_ptr(),
            len: output.len(),
        };
        let mut msg = Message {
            name: std::ptr::null_mut(),
            namelen: 0,
            iov: &mut iov,
            iovlen: 1,
            control: control.as_mut_ptr().cast(),
            controllen: 40,
            flags: 0,
        };
        // SAFETY: the socket is exclusively an AF_PACKET datagram socket,
        // never a rights-passing Unix socket. Exclusive live iov and aligned
        // CMSG_SPACE(tpacket_auxdata) buffers cover the advertised lengths.
        // On little-endian musl the two count fields include zero padding.
        let n = unsafe { recvmsg(self.fd.as_raw_fd(), &mut msg, 0) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        let aux = msg.controllen >= 36
            && control[0] >= 36
            && control[1] as u32 == 263
            && (control[1] >> 32) == 8
            && control[2] & 8 != 0;
        Ok((n as usize, aux))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal_pipe::tests::{deliver, isolated};

    #[test]
    fn ordered_renew_release_and_saturated_shutdown() {
        isolated(|| {
            let fd = signals().unwrap();
            deliver(10);
            deliver(12);
            deliver(10);
            let mut seen = [0u8; 3];
            assert_eq!(crate::unix::read_fd(fd, &mut seen).unwrap(), 3);
            assert_eq!(seen, [10, 12, 10]);
            PIPE.saturate();
            let (_, errno) = crate::unix::with_errno(22, || deliver(15));
            assert_eq!(errno, 22);
            assert!(stopping());
        });
    }
}
