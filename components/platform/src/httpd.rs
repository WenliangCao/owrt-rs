//! Fixed socket options for HTTP's numeric connection snapshots. No File or
//! TcpStream owner is fabricated for these borrowed event-loop slots.
use crate::clock::Timeval;
pub use crate::clock::{localtime, LocalTime};
use std::io;
use std::time::Duration;
unsafe extern "C" {
    fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
    fn setsockopt(
        fd: i32,
        level: i32,
        option: i32,
        value: *const std::ffi::c_void,
        size: u32,
    ) -> i32;
}
pub fn set_nonblocking(fd: i32, enabled: bool) -> io::Result<()> {
    if fd < 0 {
        return Ok(());
    }
    let enabled = i32::from(enabled);
    // SAFETY: FIONBIO reads one live i32 and does not take descriptor ownership.
    let rc = unsafe { ioctl(fd, 0x5421, &enabled as *const i32) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
pub fn set_read_timeout(fd: i32, duration: Duration) -> io::Result<()> {
    if fd < 0 {
        return Ok(());
    }
    if duration.is_zero() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut value = Timeval {
        seconds: duration.as_secs().min(i64::MAX as u64) as i64,
        micros: i64::from(duration.subsec_micros()),
    };
    if value.seconds == 0 && value.micros == 0 {
        value.micros = 1;
    }
    // SAFETY: SO_RCVTIMEO reads the exact Linux64 timeval size from live storage.
    let rc = unsafe {
        setsockopt(
            fd,
            1,
            20,
            (&value as *const Timeval).cast(),
            std::mem::size_of::<Timeval>() as u32,
        )
    };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
pub fn set_tcp_fastopen(fd: impl std::os::fd::AsFd, queue: i32) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: TCP_FASTOPEN reads one bounded scalar from live storage; the
    // borrowed socket remains owned for this call. rustix lacks this option.
    let rc = unsafe {
        setsockopt(
            fd.as_fd().as_raw_fd(),
            6,
            23,
            (&queue as *const i32).cast(),
            4,
        )
    };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Replace a disposable CGI process, with *no* PATH search or shell
/// interpretation (even on ENOEXEC). The NUL-separated argv must include
/// argv[0] and the final NUL. Returns only on error, with execve's errno.
pub fn replace_cgi(program: &std::ffi::CStr, argv: &[u8]) -> io::Error {
    use std::ffi::{c_char, CString};
    use std::os::unix::ffi::OsStringExt;

    unsafe extern "C" {
        fn execve(
            path: *const c_char,
            args: *const *const c_char,
            env: *const *const c_char,
        ) -> i32;
    }
    if argv.last() != Some(&0) || argv.first() == Some(&0) {
        return io::ErrorKind::InvalidInput.into();
    }
    let mut args: Vec<*const c_char> = argv
        .split_inclusive(|&b| b == 0)
        .map(|arg| arg.as_ptr().cast())
        .collect();
    args.push(std::ptr::null());
    // Snapshot through std, not a borrowed libc environ that another thread
    // could invalidate. Only the CGI environment supplied by the relay exists.
    let mut env = Vec::new();
    for (mut key, value) in std::env::vars_os() {
        key.push("=");
        key.push(value);
        let Ok(pair) = CString::new(key.into_vec()) else {
            return io::ErrorKind::InvalidInput.into();
        };
        env.push(pair);
    }
    let mut envp: Vec<_> = env.iter().map(|s| s.as_ptr()).collect();
    envp.push(std::ptr::null());
    let previous = match crate::unix::default_sigpipe() {
        Ok(previous) => previous,
        Err(error) => return error,
    };
    // SAFETY: program and env own terminated strings. The last byte check
    // means every argv chunk, including the last, terminates in bounds.
    // Both pointer tables have a final null. Storage is immutable and lives
    // through this synchronous syscall; no post-fork Rust runs.
    unsafe { execve(program.as_ptr(), args.as_ptr(), envp.as_ptr()) };
    let error = io::Error::last_os_error();
    let _ = crate::unix::restore_signal(13, previous);
    error
}

/// BLKGETSIZE64: the byte count for a Linux block-device download. A caller
/// that cannot query it may omit Content-Length and stream to EOF.
pub fn block_bytes(fd: impl std::os::fd::AsFd) -> io::Result<u64> {
    use std::os::fd::AsRawFd;
    // _IOR(0x12, 114, size_t) on the supported Linux LP64 targets.
    const BLKGETSIZE64: std::ffi::c_ulong = 0x80081272;
    let mut bytes = 0u64;
    // SAFETY: this fixed query writes one aligned 64-bit scalar through
    // live storage; the descriptor remains borrowed for the synchronous call.
    if unsafe { ioctl(fd.as_fd().as_raw_fd(), BLKGETSIZE64, &mut bytes as *mut u64) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(bytes)
}
