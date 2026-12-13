//! Trusted startup adapter. Business code does not perform fork or mutate
//! the process-wide environment. Foreground netifd operation never detaches.
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

#[path = "../src/main.rs"]
mod app;

use std::io;
use std::process::ExitCode;

unsafe extern "C" {
    fn daemon(nochdir: i32, noclose: i32) -> i32;
}

fn detach() -> io::Result<()> {
    let owner = owrt_platform::process_owner::ProcessOwner::acquire()?;
    // SAFETY: this standalone single-threaded binary uses the system allocator,
    // no custom atfork callbacks, and no threads or outstanding child/hook at
    // this point. Only the reviewed libc daemon operation runs within the
    // guard. Its parent _exits; there is only one continuing owner of the PID
    // file, signal pipe and CLOEXEC descriptors. The runtime has reserved
    // 0..=2 for stdio; no application owner relies on their prior contents.
    let guard = unsafe { owner.enter()? };
    // SAFETY: keep the current directory and redirect standard streams only;
    // no Rust callback, pointer, or concurrent process state is involved.
    let rc = unsafe { daemon(1, 0) };
    let error = if rc == 0 {
        None
    } else {
        Some(io::Error::last_os_error())
    };
    drop(guard);
    error.map_or(Ok(()), Err)
}

fn main() -> ExitCode {
    match app::start(detach) {
        Ok(code) => code.into(),
        Err(e) => {
            eprintln!("udhcpc: {e}");
            ExitCode::FAILURE
        }
    }
}
