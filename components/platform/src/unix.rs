//! Numeric descriptor snapshots and fixed libc process/signal contracts.
//! Raw descriptor APIs deliberately accept EBADF/POLLNVAL and never claim
//! ownership or construct BorrowedFd for a possibly stale event-loop slot.
use std::ffi::{c_char, CStr};
use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PollFd {
    pub fd: i32,
    pub events: i16,
    pub revents: i16,
}

// The supported Linux LP64 ABIs use unsigned long for nfds_t.
const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<PollFd>() == 8);
    assert!(offset_of!(PollFd, events) == 4 && offset_of!(PollFd, revents) == 6);
};

unsafe extern "C" {
    #[link_name = "poll"]
    fn system_poll(fds: *mut PollFd, count: usize, timeout: i32) -> i32;
    fn fcntl(fd: i32, operation: i32, ...) -> i32;
    fn signal(number: i32, handler: usize) -> usize;
    fn strerror(error: i32) -> *const c_char;
    fn read(fd: i32, data: *mut std::ffi::c_void, length: usize) -> isize;
    fn write(fd: i32, data: *const std::ffi::c_void, length: usize) -> isize;
}

pub fn poll_once(fds: &mut [PollFd], timeout: i32) -> io::Result<usize> {
    // SAFETY: initialized pollfd storage covers count entries exclusively for
    // this call. The kernel defines ignored/invalid FD slots; no FD is owned.
    let result = unsafe { system_poll(fds.as_mut_ptr(), fds.len(), timeout) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result as usize)
    }
}

pub fn poll_fds(fds: &mut [PollFd], timeout: i32) -> io::Result<usize> {
    loop {
        match poll_once(fds, timeout) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => (),
            result => return result,
        }
    }
}

pub fn set_nonblocking(fd: i32) -> io::Result<()> {
    // SAFETY: these fixed fcntl operations only read/set scalar flags. An
    // invalid numeric slot yields EBADF and does not create an FD owner.
    let flags = unsafe { fcntl(fd, 3) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: flags came from F_GETFL; the only added bit is O_NONBLOCK.
    if unsafe { fcntl(fd, 4, flags | rustix::fs::OFlags::NONBLOCK.bits() as i32) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Opaque disposition returned by libc; callers cannot invent function pointers.
#[derive(Clone, Copy, Debug)]
pub struct SignalDisposition(usize);

fn disposition(number: i32, handler: usize) -> io::Result<SignalDisposition> {
    // SAFETY: private callers supply only SIG_IGN, a typed fixed handler, or a
    // prior successful libc disposition. libc validates the scalar signal.
    let old = unsafe { signal(number, handler) };
    if old == usize::MAX {
        Err(io::Error::last_os_error())
    } else {
        Ok(SignalDisposition(old))
    }
}
pub(crate) fn default_sigpipe() -> io::Result<SignalDisposition> {
    // Match Command's exec path: Rust starts with SIGPIPE ignored, but an
    // external CGI producer should see SIG_DFL when its consumer disappears.
    disposition(13, 0)
}
pub fn ignore_signal(number: i32) -> io::Result<SignalDisposition> {
    disposition(number, 1)
}
pub fn restore_signal(number: i32, previous: SignalDisposition) -> io::Result<()> {
    disposition(number, previous.0).map(|_| ())
}
pub fn observe_signal(number: i32) -> io::Result<SignalDisposition> {
    let previous = ignore_signal(number)?;
    restore_signal(number, previous)?;
    Ok(previous)
}
/// Register a process-wide signal handler.
///
/// # Safety
/// `handler` and everything it calls must be async-signal-safe, including when
/// interrupting another invocation. It must not allocate, lock, unwind, or use
/// non-reentrant library functions. Any referenced state must remain valid for
/// every possible delivery while the handler is installed.
///
/// ```compile_fail
/// extern "C" fn handler(_: i32) {}
/// owrt_platform::unix::set_signal_handler(1, handler).unwrap();
/// ```
pub unsafe fn set_signal_handler(number: i32, handler: extern "C" fn(i32)) -> io::Result<()> {
    disposition(number, handler as usize).map(|_| ())
}
/// Keep the original shell/CLI SIGPIPE inheritance across Command's runtime.
pub fn inherit_signal(command: &mut Command, number: i32, previous: SignalDisposition) {
    // SAFETY: the fixed hook only calls signal(2), with a libc-provided
    // disposition. It neither allocates nor invokes business Rust before exec.
    unsafe {
        command.pre_exec(move || restore_signal(number, previous));
    }
}

/// libc changes credentials process-wide, unlike raw per-thread Linux syscalls.
pub fn drop_privileges(uid: u32, gid: u32) -> io::Result<()> {
    crate::identity::set_gid(gid)?;
    crate::identity::set_uid(uid)
}
/// Clear the owned memory region even if its owner is about to be dropped.
/// This does not claim to erase registers, prior copies, swap or OS buffers.
pub fn wipe_bytes(bytes: &mut [u8]) {
    for byte in bytes {
        // SAFETY: each unique, live, aligned u8 is exclusively borrowed for
        // this store. Volatile stores cannot be elided as dead writes.
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

pub fn error_text(code: i32) -> String {
    // SAFETY: target musl returns a static terminated string; supported glibc
    // keeps unknown-error storage thread-local. Copy before the next call.
    let text = unsafe { strerror(code) };
    if text.is_null() {
        String::new()
    } else {
        // SAFETY: non-null successful strerror output is terminated libc data.
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    }
}
pub fn read_fd(fd: i32, bytes: &mut [u8]) -> io::Result<usize> {
    // SAFETY: the exclusive slice bounds every kernel write, including EBADF.
    let result = unsafe { read(fd, bytes.as_mut_ptr().cast(), bytes.len()) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result as usize)
    }
}
pub fn write_fd(fd: i32, bytes: &[u8]) -> isize {
    // SAFETY: initialized shared bytes remain live throughout write(2); no
    // ownership is inferred from fd. write is also async-signal-safe.
    unsafe { write(fd, bytes.as_ptr().cast(), bytes.len()) }
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn __errno_location() -> *mut i32;
}

/// A full nonblocking pipe already means a wake is pending. A handler
/// must not leak the resulting EAGAIN into the interrupted code.
pub(crate) fn wake(fd: i32, byte: u8) {
    if fd < 0 {
        return;
    }
    // SAFETY: this thread's errno is live for the duration of a single
    // async-signal-safe write. The byte is on the stack; no FD is adopted.
    unsafe {
        let errno = __errno_location();
        let saved = *errno;
        write_fd(fd, &[byte]);
        *errno = saved;
    }
}

#[cfg(test)]
/// Synchronous errno observation used by signal regression tests.
pub(crate) fn with_errno<R>(value: i32, action: impl FnOnce() -> R) -> (R, i32) {
    struct Restore(*mut i32, i32);
    impl Drop for Restore {
        fn drop(&mut self) {
            // SAFETY: the guard never escapes this thread's synchronous call.
            unsafe {
                *self.0 = self.1;
            }
        }
    }
    // SAFETY: Linux exposes this live thread's errno; no pointer escapes.
    let pointer = unsafe { __errno_location() };
    // SAFETY: pointer belongs to the calling thread for the whole operation.
    let restore = unsafe {
        let previous = *pointer;
        *pointer = value;
        Restore(pointer, previous)
    };
    let result = action();
    // SAFETY: callback completed synchronously on the same thread.
    let observed = unsafe { *pointer };
    drop(restore);
    (result, observed)
}
