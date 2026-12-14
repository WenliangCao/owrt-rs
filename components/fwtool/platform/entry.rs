//! Single-threaded libc entry. No runtime, allocator or buffered stdio is
//! needed between exec and the end of this one-shot command.
#![cfg_attr(not(test), no_main)]
#![cfg_attr(all(not(test), panic = "abort"), no_std)]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

// musl does not automatically add the C startup library to no_std binaries.
#[cfg(all(not(test), target_env = "musl", panic = "abort"))]
#[link(name = "c")]
unsafe extern "C" {}

#[cfg(all(not(test), panic = "abort"))]
#[panic_handler]
fn abort(_: &core::panic::PanicInfo<'_>) -> ! {
    // SAFETY: stop on an invariant violation; no return or unwinding over C.
    unsafe { libc::abort() }
}

#[cfg(not(test))]
#[unsafe(no_mangle)]
/// # Safety
/// Called once by libc with its live, NUL-terminated argument vector, before
/// any threads or signal handlers that might close an inherited descriptor.
pub unsafe extern "C" fn main(argc: libc::c_int, argv: *const *const libc::c_char) -> libc::c_int {
    use core::ffi::CStr;
    use rustix::fd::BorrowedFd;

    let inherited = |fd| {
        // SAFETY: F_GETFD has no third argument. This process neither closes
        // nor transfers inherited FDs. Check before opening *any* pathname;
        // an initially absent stdout must never alias a later open.
        if unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0 {
            None
        } else {
            // SAFETY: validated above, borrowed only until command returns.
            Some(unsafe { BorrowedFd::borrow_raw(fd) })
        }
    };
    // musl always stops; GNU getopt normally permutes arguments instead.
    #[cfg(target_env = "gnu")]
    // SAFETY: static, terminated variable name; no concurrent environment
    // mutation, no dereference or retention of the result.
    let stop_at_operand = !unsafe { libc::getenv(c"POSIXLY_CORRECT".as_ptr()) }.is_null();
    #[cfg(not(target_env = "gnu"))]
    let stop_at_operand = true;
    let streams = owrt_fwtool::Environment {
        stop_at_operand,
        input: inherited(0),
        output: inherited(1),
        error: inherited(2),
    };
    // SAFETY: SIG_IGN is a fixed disposition, not a callback. Let the write
    // loop observe EFBIG so an in-progress append can roll back. No children.
    if unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) } == libc::SIG_ERR {
        return 1;
    }
    let args = (0..argc.max(0) as usize).map(|i| {
        // SAFETY: libc guarantees argc valid pointers and terminated strings,
        // borrowed only for this invocation; no argv permutation or mutation.
        unsafe { CStr::from_ptr(*argv.add(i)) }
    });
    owrt_fwtool::command(args, streams)
}
