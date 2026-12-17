//! Three Linux storage calls without safe rustix equivalents. No raw erase,
//! flash writes, attachment of host paths or persistent loop reservations.
use rustix::ioctl::{ioctl, Getter, Ioctl, IoctlOutput, Opcode, Setter};
use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt};

struct IsMapped(i32);

// SAFETY: Linux mtd/ubi-user.h UBI_IOCEBISMAP on both supported LP64 targets
// takes a pointer to a live, aligned __s32 and returns 0/1 as the syscall
// result, NOT via that pointer despite the historical _IOR encoding.
unsafe impl Ioctl for IsMapped {
    type Output = bool;
    const IS_MUTATING: bool = true;

    fn opcode(&self) -> Opcode {
        0x8004_4f05
    }

    fn as_ptr(&mut self) -> *mut c_void {
        std::ptr::from_mut(&mut self.0).cast()
    }

    unsafe fn output_from_ptr(out: IoctlOutput, _: *mut c_void) -> rustix::io::Result<bool> {
        match out {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(rustix::io::Errno::IO),
        }
    }
}

/// Check the mapping of every logical eraseblock in a UBI volume. A read
/// error is not proof of an empty volume. Caller validates the volume and
/// supplies its positive sysfs reserved_ebs count.
pub fn ubi_unmapped(volume: &File, count: i32) -> io::Result<bool> {
    let meta = volume.metadata()?;
    if !meta.file_type().is_char_device() || count <= 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let id = meta.rdev();
    let subsystem = std::fs::read_link(format!(
        "/sys/dev/char/{}:{}/subsystem",
        rustix::fs::major(id),
        rustix::fs::minor(id)
    ))?;
    if subsystem.file_name().is_none_or(|name| name != "ubi") || rustix::fs::minor(id) == 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    for leb in 0..count {
        // SAFETY: validated UBI char volume, borrowed for the synchronous
        // call. IsMapped owns its only argument and never borrows the result.
        if unsafe { ioctl(volume, IsMapped(leb)) }? {
            return Ok(false);
        }
    }
    Ok(true)
}

// linux/loop.h: two u32, loop_info64 (232 B), eight reserved u64.
// Group unused zero fields explicitly; no uninitialized bytes reach Linux.
#[repr(C)]
struct LoopConfig {
    fd: u32,
    block_size: u32,
    identifiers: [u64; 3],
    offset: u64,
    size_limit: u64,
    number_and_cipher: [u32; 3],
    flags: u32,
    names_key_init_reserved: [u64; 30],
}

const _: () = {
    assert!(std::mem::size_of::<LoopConfig>() == 304);
    assert!(std::mem::offset_of!(LoopConfig, offset) == 32);
    assert!(std::mem::offset_of!(LoopConfig, flags) == 60);
};

/// Atomically configure a free loop device over a block-device tail.
/// The caller keeps the returned-to loop fd open through mount. Linux
/// releases the binding on the last close, even after a failed mount.
/// Never clears or reconfigures a busy slot.
pub fn loop_tail(slot: &File, disk: &File, offset: u64) -> io::Result<()> {
    let meta = slot.metadata()?;
    if !meta.file_type().is_block_device()
        || rustix::fs::major(meta.rdev()) != 7
        || !disk.metadata()?.file_type().is_block_device()
        || offset == 0
        || !offset.is_multiple_of(512)
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let config = LoopConfig {
        fd: disk.as_raw_fd() as u32,
        block_size: 0,
        identifiers: [0; 3],
        offset,
        size_limit: 0,
        number_and_cipher: [0; 3],
        flags: 4, // LO_FLAGS_AUTOCLEAR
        names_key_init_reserved: [0; 30],
    };
    // SAFETY: LOOP_CONFIGURE reads one complete initialized loop_config
    // (layout above); both Files live for the call, and on success Linux
    // holds its own reference to the backing block device.
    unsafe { ioctl(slot, Setter::<0x4c0a, LoopConfig>::new(config)) }?;
    Ok(())
}

// linux/loop.h loop_info64 (232 B), which LOOP_GET_STATUS64 fills completely.
#[repr(C)]
struct LoopInfo {
    device: u64,
    inode: u64,
    rdevice: u64,
    offset: u64,
    size_limit: u64,
    number_type_key_size_flags: [u32; 4],
    names_and_key: [u8; 160],
    init: [u64; 2],
}

const _: () = {
    assert!(std::mem::size_of::<LoopInfo>() == 232);
    assert!(std::mem::offset_of!(LoopInfo, rdevice) == 16);
    assert!(std::mem::offset_of!(LoopInfo, offset) == 24);
};

/// The backing block device (major, minor) and byte offset of a bound loop
/// device, as the kernel records them. The sysfs `backing_file` text is a
/// path relative to whatever mount the binder saw: after the preinit pivot a
/// slot bound through `/dev/vda` reads back as `/vda`, so it is no identity.
/// An unbound slot fails with ENXIO.
pub fn loop_backing(slot: &File) -> io::Result<(u32, u32, u64)> {
    let meta = slot.metadata()?;
    if !meta.file_type().is_block_device() || rustix::fs::major(meta.rdev()) != 7 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // SAFETY: LOOP_GET_STATUS64 writes one complete loop_info64 (layout
    // above, every bit pattern valid) into the getter's own buffer; the
    // File is borrowed for the synchronous call.
    let info = unsafe { ioctl(slot, Getter::<0x4c05, LoopInfo>::new()) }?;
    let (major, minor) = huge_decode(info.rdevice);
    Ok((major, minor, info.offset))
}

/// Inverse of Linux huge_encode_dev: minor bits 0-7, a 12-bit major, then
/// the rest of the minor. Not the libc dev_t layout for large numbers.
fn huge_decode(dev: u64) -> (u32, u32) {
    let major = (dev >> 8) & 0xfff;
    let minor = (dev & 0xff) | ((dev >> 12) & 0xf_ff00);
    (major as u32, minor as u32)
}

#[cfg(test)]
mod tests {
    use super::huge_decode;

    #[test]
    fn decodes_the_kernel_device_encoding() {
        // new_encode_dev(major, minor) = (minor & 0xff) | (major << 8) | ((minor & !0xff) << 12)
        for (major, minor) in [(7u32, 0u32), (254, 0), (259, 300), (4095, 0xf_ffff)] {
            let encoded =
                u64::from(minor & 0xff) | u64::from(major) << 8 | u64::from(minor & !0xff) << 12;
            assert_eq!(huge_decode(encoded), (major, minor));
        }
    }
}
