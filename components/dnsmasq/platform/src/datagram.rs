//! Bounded message I/O for the pktinfo ABI not exposed by rustix 1.1.5.
//! Packet policy, ancillary encoding/decoding and retry decisions stay outside.

use std::io;
use std::os::fd::{AsFd, AsRawFd};

/// Linux LP64 sockaddr and cmsghdr storage with explicit alignment.
#[repr(C, align(8))]
#[derive(Debug, Clone, Copy)]
pub struct AlignedBytes<const N: usize>(pub [u8; N]);

#[derive(Debug, Clone, Copy)]
pub struct Received {
    pub len: usize,
    pub address_len: u32,
    pub control_len: usize,
    pub flags: i32,
}

pub fn receive(
    fd: impl AsFd,
    packet: &mut [u8],
    address: &mut AlignedBytes<32>,
    control: &mut AlignedBytes<40>,
) -> io::Result<Received> {
    let mut vector = super::IoVec {
        base: packet.as_mut_ptr(),
        len: packet.len(),
    };
    let mut message = super::MsgHdr {
        name: address.0.as_mut_ptr(),
        namelen: address.0.len() as u32,
        iov: &mut vector,
        iovlen: 1,
        control: control.0.as_mut_ptr(),
        controllen: control.0.len(),
        flags: 0,
    };
    // SAFETY: every field points into distinct initialized storage borrowed
    // for this call. Capacities bound kernel writes; no pointer is retained.
    // One iovec and 40 control bytes fit both musl and glibc LP64 count fields.
    let len = unsafe { super::recvmsg(fd.as_fd().as_raw_fd(), &mut message, 0) };
    if len < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Received {
        len: len as usize,
        address_len: message.namelen.min(address.0.len() as u32),
        control_len: message.controllen.min(control.0.len()),
        flags: message.flags,
    })
}

pub const MAX_BATCH: usize = 16;
const MSG_DONTWAIT: i32 = 0x40;

#[derive(Debug, Clone, Copy)]
pub struct BatchSendItem<'a> {
    pub packet: &'a [u8],
    pub address: &'a AlignedBytes<32>,
    pub address_len: u32,
    pub control: Option<(&'a AlignedBytes<40>, usize)>,
}

pub fn receive_batch(
    fd: impl AsFd,
    packets: &mut [u8],
    stride: usize,
    addresses: &mut [AlignedBytes<32>],
    mut controls: Option<&mut [AlignedBytes<40>]>,
    out: &mut [Received],
    count: usize,
) -> io::Result<usize> {
    let count = count.min(MAX_BATCH).min(addresses.len()).min(out.len());
    if count == 0 || stride == 0 || packets.len() < count * stride {
        return Ok(0);
    }
    if let Some(controls) = controls.as_ref() {
        if controls.len() < count {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    let mut iovecs = [super::IoVec {
        base: std::ptr::null_mut(),
        len: 0,
    }; MAX_BATCH];
    let mut msgs = [super::MMsgHdr {
        msg_hdr: super::MsgHdr {
            name: std::ptr::null_mut(),
            namelen: 0,
            iov: std::ptr::null_mut(),
            iovlen: 0,
            control: std::ptr::null_mut(),
            controllen: 0,
            flags: 0,
        },
        msg_len: 0,
        _pad: 0,
    }; MAX_BATCH];
    let base_ptr = packets.as_mut_ptr();
    for i in 0..count {
        iovecs[i] = super::IoVec {
            // SAFETY: `packets.len() >= count * stride`, so each slot slice
            // `i * stride .. (i + 1) * stride` is disjoint and in bounds.
            base: unsafe { base_ptr.add(i * stride) },
            len: stride,
        };
        let (control_ptr, control_len) = match controls.as_deref_mut() {
            Some(c) => (c[i].0.as_mut_ptr(), c[i].0.len()),
            None => (std::ptr::null_mut(), 0),
        };
        msgs[i].msg_hdr = super::MsgHdr {
            name: addresses[i].0.as_mut_ptr(),
            namelen: addresses[i].0.len() as u32,
            iov: &mut iovecs[i],
            iovlen: 1,
            control: control_ptr,
            controllen: control_len,
            flags: 0,
        };
    }
    // SAFETY: Every mmsghdr points to distinct initialized per-slot storage
    // that stays live and pinned for the duration of recvmmsg.
    let received = unsafe {
        super::recvmmsg(
            fd.as_fd().as_raw_fd(),
            msgs.as_mut_ptr(),
            count as u32,
            MSG_DONTWAIT,
            std::ptr::null_mut(),
        )
    };
    if received < 0 {
        return Err(io::Error::last_os_error());
    }
    let received = (received as usize).min(count);
    for i in 0..received {
        out[i] = Received {
            len: msgs[i].msg_len as usize,
            address_len: msgs[i].msg_hdr.namelen.min(32),
            control_len: msgs[i].msg_hdr.controllen.min(40),
            flags: msgs[i].msg_hdr.flags,
        };
    }
    Ok(received)
}

pub fn send_batch(fd: impl AsFd, items: &[BatchSendItem<'_>]) -> io::Result<usize> {
    let count = items.len().min(MAX_BATCH);
    if count == 0 {
        return Ok(0);
    }
    if count == 1 {
        let item = items[0];
        let res = match item.control {
            Some((control, len)) if len != 0 => send(
                fd,
                item.packet,
                item.address,
                item.address_len,
                control,
                len,
            ),
            _ => send_direct(fd, item.packet, item.address, item.address_len),
        };
        return res.map(|_| 1);
    }
    let mut iovecs = [super::IoVec {
        base: std::ptr::null_mut(),
        len: 0,
    }; MAX_BATCH];
    let mut msgs = [super::MMsgHdr {
        msg_hdr: super::MsgHdr {
            name: std::ptr::null_mut(),
            namelen: 0,
            iov: std::ptr::null_mut(),
            iovlen: 0,
            control: std::ptr::null_mut(),
            controllen: 0,
            flags: 0,
        },
        msg_len: 0,
        _pad: 0,
    }; MAX_BATCH];
    for i in 0..count {
        let item = items[i];
        if item.address_len as usize > item.address.0.len() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        iovecs[i] = super::IoVec {
            base: item.packet.as_ptr().cast_mut(),
            len: item.packet.len(),
        };
        let (control_ptr, control_len) = match item.control {
            Some((control, len)) if len != 0 => {
                if len > control.0.len() {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                (control.0.as_ptr().cast_mut(), len)
            }
            _ => (std::ptr::null_mut(), 0),
        };
        msgs[i].msg_hdr = super::MsgHdr {
            name: item.address.0.as_ptr().cast_mut(),
            namelen: item.address_len,
            iov: &mut iovecs[i],
            iovlen: 1,
            control: control_ptr,
            controllen: control_len,
            flags: 0,
        };
    }
    let raw_fd = fd.as_fd().as_raw_fd();
    let mut sent_total = 0usize;
    while sent_total < count {
        // SAFETY: sendmmsg only reads live initialized buffers for `sent_total..count`.
        let sent = unsafe {
            super::sendmmsg(
                raw_fd,
                msgs[sent_total..].as_mut_ptr(),
                (count - sent_total) as u32,
                0,
            )
        };
        if sent < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return if sent_total > 0 {
                Ok(sent_total)
            } else {
                Err(err)
            };
        }
        if sent == 0 {
            break;
        }
        sent_total += sent as usize;
    }
    Ok(sent_total)
}

pub fn receive_direct(
    fd: impl AsFd,
    packet: &mut [u8],
    address: &mut AlignedBytes<32>,
    flags: i32,
) -> io::Result<(usize, u32)> {
    let mut address_len = address.0.len() as u32;
    // SAFETY: packet and address point to distinct initialized storage borrowed
    // for this call. Capacities bound kernel writes; no pointer is retained.
    let len = unsafe {
        super::recvfrom(
            fd.as_fd().as_raw_fd(),
            packet.as_mut_ptr().cast(),
            packet.len(),
            flags,
            address.0.as_mut_ptr(),
            &mut address_len,
        )
    };
    if len < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((len as usize, address_len.min(address.0.len() as u32)))
}

pub fn send_direct(
    fd: impl AsFd,
    packet: &[u8],
    address: &AlignedBytes<32>,
    address_len: u32,
) -> io::Result<usize> {
    if address_len as usize > address.0.len() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // SAFETY: sendto only reads these live initialized buffers, lengths are
    // bounded, and the descriptor is borrowed for this single send attempt.
    let len = unsafe {
        super::sendto(
            fd.as_fd().as_raw_fd(),
            packet.as_ptr().cast(),
            packet.len(),
            0,
            address.0.as_ptr(),
            address_len,
        )
    };
    if len < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(len as usize)
    }
}

pub fn send(
    fd: impl AsFd,
    packet: &[u8],
    address: &AlignedBytes<32>,
    address_len: u32,
    control: &AlignedBytes<40>,
    control_len: usize,
) -> io::Result<usize> {
    if address_len as usize > address.0.len() || control_len > control.0.len() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut vector = super::IoVec {
        base: packet.as_ptr().cast_mut(),
        len: packet.len(),
    };
    let message = super::MsgHdr {
        name: address.0.as_ptr().cast_mut(),
        namelen: address_len,
        iov: &mut vector,
        iovlen: 1,
        control: if control_len == 0 {
            std::ptr::null_mut()
        } else {
            control.0.as_ptr().cast_mut()
        },
        controllen: control_len,
        flags: 0,
    };
    // SAFETY: sendmsg only reads these live initialized buffers despite the
    // mutable pointer types in POSIX iovec/msghdr. All lengths are bounded and
    // the descriptor is borrowed; a call performs exactly one send attempt.
    let len = unsafe { super::sendmsg(fd.as_fd().as_raw_fd(), &message, 0) };
    if len < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(len as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sockaddr_and_control_storage_are_exact_and_aligned() {
        assert_eq!(std::mem::size_of::<AlignedBytes<32>>(), 32);
        assert_eq!(std::mem::size_of::<AlignedBytes<40>>(), 40);
        assert_eq!(std::mem::align_of::<AlignedBytes<40>>(), 8);
    }
}
