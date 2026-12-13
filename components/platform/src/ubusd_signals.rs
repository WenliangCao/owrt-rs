//! Fixed ubusd reload/stop signals and their process-owned wake pipe.

use crate::signal_pipe::SignalPipe;
use std::io;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};

static RELOAD: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static PIPE: SignalPipe = SignalPipe::new(0);

extern "C" fn on_hangup(_: i32) {
    RELOAD.store(true, Ordering::SeqCst);
    wake();
}

extern "C" fn on_stop(_: i32) {
    STOP.store(true, Ordering::SeqCst);
    wake();
}

fn wake() {
    PIPE.wake();
}

/// Install fixed HUP/TERM/INT handlers and return the wake reader's descriptor.
///
/// Both nonblocking, close-on-exec ends remain platform-owned until process
/// exit or exec, so handlers cannot target a dropped/reused descriptor.
/// Repeated calls reuse the same pipe. Pipe errors propagate; registration is
/// best effort, preserving ubusd startup behavior. No callbacks are accepted.
pub fn install() -> io::Result<RawFd> {
    let reader = PIPE.install()?;
    // SAFETY: these fixed callbacks touch only lock-free static atomics and
    // the errno-preserving write to the permanent nonblocking pipe above.
    // Neither callback allocates, locks, unwinds or invokes application code.
    unsafe {
        let _ = crate::unix::set_signal_handler(1, on_hangup);
        let _ = crate::unix::set_signal_handler(15, on_stop);
        let _ = crate::unix::set_signal_handler(2, on_stop);
    }
    Ok(reader)
}

/// Consume the reload request; draining the pipe never consumes this flag.
pub fn take_reload() -> bool {
    RELOAD.swap(false, Ordering::SeqCst)
}

/// Whether TERM/INT has requested event-loop termination.
pub fn stop_requested() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// Drain queued bytes before the event loop examines reload and stop flags.
pub fn drain() {
    PIPE.drain();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal_pipe::tests::{deliver, isolated};

    #[test]
    fn saturated_pipe_preserves_errno_and_independent_reload_stop_flags() {
        isolated(|| {
            let read = install().unwrap();
            assert_eq!(install().unwrap(), read);
            let reader = PIPE.saturate();
            let (_, errno) = crate::unix::with_errno(22, || deliver(1));
            assert_eq!(errno, 22);
            assert!(take_reload());
            assert!(!take_reload());
            assert!(!stop_requested());
            for signal in [2, 15] {
                STOP.store(false, Ordering::SeqCst);
                let (_, errno) = crate::unix::with_errno(22, || deliver(signal));
                assert_eq!(errno, 22);
                assert!(stop_requested());
            }
            deliver(1);
            drain();
            assert!(take_reload());
            assert!(stop_requested());
            let mut byte = [1];
            assert_eq!(
                rustix::io::read(reader, &mut byte),
                Err(rustix::io::Errno::AGAIN)
            );
            wake();
            assert_eq!(rustix::io::read(reader, &mut byte).unwrap(), 1);
            assert_eq!(byte, [0]);
        });
    }
}
