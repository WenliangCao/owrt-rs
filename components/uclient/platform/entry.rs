//! One-shot Linux argv adapter. Like the uci and fw4 applets, this has
//! a libc entry; no business code sees a pointer into process storage.
#![cfg_attr(not(test), no_main)]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

#[cfg(not(test))]
#[unsafe(no_mangle)]
/// # Safety
/// The Linux C runtime supplies argc valid, separate, writable terminated
/// argument strings at single-threaded startup. Do not call from Rust.
pub unsafe extern "C" fn main(argc: i32, argv: *mut *mut std::ffi::c_char) -> i32 {
    // As with the Rust runtime prologue, keep a closed stdio slot from
    // being reused as a network or input descriptor. Use a read-only
    // placeholder: writes to an absent stdout must fail, not disappear.
    use std::os::fd::{AsRawFd, IntoRawFd};
    loop {
        let Ok(fd) = rustix::fs::open(
            "/dev/null",
            rustix::fs::OFlags::RDONLY,
            rustix::fs::Mode::empty(),
        ) else {
            return 1;
        };
        if fd.as_raw_fd() > 2 {
            break;
        }
        let _ = fd.into_raw_fd();
    }
    let mut args = Vec::new();
    for index in 0..argc.max(0) as usize {
        // SAFETY: argv[index] is a live C string for this startup call.
        let ptr = unsafe { *argv.add(index) };
        // SAFETY: copy before touching the original; no borrow survives.
        let arg = unsafe { std::ffi::CStr::from_ptr(ptr) }.to_bytes().to_vec();
        if index != 0 {
            // SAFETY: only non-NUL bytes of our own writable argument.
            // Mask even URL userinfo, request headers and inline bodies.
            unsafe { ptr.write_bytes(b'*', arg.len()) };
        }
        args.push(arg);
    }
    if owrt_platform::unix::ignore_signal(owrt_ubus::sys::SIGPIPE).is_err() {
        return 1;
    }
    owrt_uclient::cli::run(args)
}
