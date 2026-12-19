//! One bounded Unix-stream send/receive with libubus's exact one-FD ancillary
//! capacity. Numeric sockets are existing event-loop snapshots, not new owners;
//! rustix's AsFd interface cannot represent invalid/stale slots without inventing
//! a borrow. Retry, deadlines, framing and backpressure stay in the ubus crates.
use std::io::{self, IoSlice};
use std::os::fd::{FromRawFd, OwnedFd};

#[repr(C)]
struct IoVec {
    base: *mut u8,
    len: usize,
}
#[repr(C)]
struct MsgHdr {
    name: *mut u8,
    namelen: u32,
    iov: *mut IoVec,
    iovlen: usize,
    control: *mut u8,
    controllen: usize,
    flags: i32,
}
#[repr(align(8))]
struct Control([u8; 24]);
// tools/testsrc/abi_assert.c checks the matching SDK definitions. On musl
// iovlen and controllen are 32-bit counts followed by zero padding.
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<IoVec>() == 16 && offset_of!(IoVec, len) == 8);
    assert!(size_of::<MsgHdr>() == 56 && offset_of!(MsgHdr, namelen) == 8);
    assert!(offset_of!(MsgHdr, iov) == 16 && offset_of!(MsgHdr, iovlen) == 24);
    assert!(offset_of!(MsgHdr, control) == 32 && offset_of!(MsgHdr, controllen) == 40);
    assert!(offset_of!(MsgHdr, flags) == 48);
    assert!(size_of::<Control>() == 24 && align_of::<Control>() == 8);
};

unsafe extern "C" {
    fn send(fd: i32, buf: *const u8, len: usize, flags: i32) -> isize;
    fn recv(fd: i32, buf: *mut u8, len: usize, flags: i32) -> isize;
    fn sendmsg(fd: i32, message: *const MsgHdr, flags: i32) -> isize;
    fn recvmsg(fd: i32, message: *mut MsgHdr, flags: i32) -> isize;
}

pub fn send_slices(
    fd: i32,
    slices: &[IoSlice<'_>],
    passed_fd: Option<i32>,
    nonblocking: bool,
) -> io::Result<usize> {
    if slices.len() > i32::MAX as usize {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let flags = if nonblocking { 0x40 } else { 0 };
    if passed_fd.is_none() && slices.len() == 1 {
        let slice: &[u8] = &slices[0];
        // SAFETY: `slice` is a valid readable buffer for the duration of the call.
        let n = unsafe { send(fd, slice.as_ptr(), slice.len(), flags) };
        return if n < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(n as usize)
        };
    }
    let mut control = std::mem::MaybeUninit::<Control>::uninit();
    let mut message = MsgHdr {
        name: std::ptr::null_mut(),
        namelen: 0,
        iov: slices.as_ptr().cast_mut().cast(),
        iovlen: slices.len(),
        control: std::ptr::null_mut(),
        controllen: 0,
        flags: 0,
    };
    if let Some(passed) = passed_fd {
        let mut buf = Control([0; 24]);
        buf.0[..8].copy_from_slice(&20u64.to_ne_bytes());
        buf.0[8..12].copy_from_slice(&1i32.to_ne_bytes()); // SOL_SOCKET
        buf.0[12..16].copy_from_slice(&1i32.to_ne_bytes()); // SCM_RIGHTS
        buf.0[16..20].copy_from_slice(&passed.to_ne_bytes());
        let ptr = control.write(buf).0.as_mut_ptr();
        message.control = ptr;
        message.controllen = 20; // CMSG_LEN(int), not SPACE: retain one-FD contract.
    }
    // SAFETY: Unix IoSlice is ABI-compatible with iovec and owns each payload
    // borrow. sendmsg only reads these vectors/bytes. The aligned control (when
    // initialized) and message outlive the call, counts fit target musl's 32-bit
    // fields (upper padding zero); no numeric FD is adopted or assumed valid.
    let n = unsafe { sendmsg(fd, &message, flags) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(n as usize)
    }
}

pub fn recv_into(
    fd: i32,
    bytes: &mut [u8],
    want_fd: bool,
    nonblocking: bool,
) -> io::Result<(usize, Option<OwnedFd>)> {
    let flags = if nonblocking { 0x40 } else { 0 };
    if !want_fd {
        // SAFETY: `bytes` is an exclusive initialized writable buffer.
        // Without ancillary control space the kernel discards any SCM_RIGHTS.
        let n = unsafe { recv(fd, bytes.as_mut_ptr(), bytes.len(), flags) };
        return if n < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok((n as usize, None))
        };
    }
    let mut vector = IoVec {
        base: bytes.as_mut_ptr(),
        len: bytes.len(),
    };
    let mut control = Control([0; 24]);
    let mut message = MsgHdr {
        name: std::ptr::null_mut(),
        namelen: 0,
        iov: &mut vector,
        iovlen: 1,
        control: control.0.as_mut_ptr(),
        controllen: 20,
        flags: 0,
    };
    // SAFETY: exclusive initialized payload/control storage is bounded by the
    // supplied lengths. Linux closes SCM_RIGHTS exceeding this one-int capacity.
    let n = unsafe { recvmsg(fd, &mut message, flags) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    let received = if message.controllen >= 20
        && i32::from_ne_bytes(control.0[8..12].try_into().unwrap()) == 1
        && i32::from_ne_bytes(control.0[12..16].try_into().unwrap()) == 1
    {
        let raw = i32::from_ne_bytes(control.0[16..20].try_into().unwrap());
        if raw >= 0 {
            // SAFETY: only a successful kernel SCM_RIGHTS receive can supply
            // this fresh descriptor. One owner is created; no raw-adopt API.
            Some(unsafe { OwnedFd::from_raw_fd(raw) })
        } else {
            None
        }
    } else {
        None
    };
    Ok((n as usize, received))
}

/// Reuse this module's checked Linux LP64 msghdr for IPv6 packet information
/// plus hop limit. An IPv6 endpoint cannot deliver SCM_RIGHTS.
pub(crate) fn recv_ipv6(
    fd: &crate::odhcp6c::Endpoint,
    buf: &mut [u8],
    source: &mut [u8; 28],
    control: &mut [u8; 64],
) -> io::Result<Option<(usize, usize)>> {
    use std::os::fd::AsRawFd;
    let mut vector = IoVec {
        base: buf.as_mut_ptr(),
        len: buf.len(),
    };
    let mut msg = MsgHdr {
        name: source.as_mut_ptr(),
        namelen: 28,
        iov: &mut vector,
        iovlen: 1,
        control: control.as_mut_ptr(),
        controllen: control.len(),
        flags: 0,
    };
    // SAFETY: endpoint is borrowed for this call, vector, name and control
    // are distinct exclusive initialized byte buffers of the lengths given.
    // recvmsg copies data to opaque byte pointers (no aligned dereferences);
    // the 32-bit musl count slots have zero high padding on these targets.
    let n = unsafe { recvmsg(fd.as_raw_fd(), &mut msg, 0x40) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    // MSG_TRUNC or MSG_CTRUNC, or a peer without a full sockaddr_in6.
    if msg.flags & (32 | 8) != 0
        || msg.namelen != 28
        || n as usize > buf.len()
        || msg.controllen > control.len()
    {
        return Ok(None);
    }
    Ok(Some((n as usize, msg.controllen)))
}
