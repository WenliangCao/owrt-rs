//! Fixed rpcd signals and the process-owned nonblocking wake pipe.

use crate::signal_pipe::SignalPipe;
use std::io;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicI32, Ordering};

const SIGHUP: i32 = 1;
const SIGUSR1: i32 = 10;
const SIGCHLD: i32 = 17;
static SIGNAL: AtomicI32 = AtomicI32::new(0);
static PIPE: SignalPipe = SignalPipe::new(1);

/// A non-child signal consumed by the rpcd event loop.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Hangup,
    Stop,
}

extern "C" fn handle_signal(signal: i32) {
    if signal != SIGCHLD {
        SIGNAL.store(signal, Ordering::SeqCst);
    }
    wake();
}

/// Install rpcd's fixed handlers and return its wake reader's descriptor.
///
/// The platform owns both nonblocking, close-on-exec ends until process exit
/// or exec, matching the daemon's lifetime. Repeated calls reuse them. Keeping
/// ownership here prevents an in-flight handler from writing to a reused FD.
/// Pipe creation errors propagate; signal registration remains best effort,
/// as in rpcd's existing startup path. No arbitrary callback is accepted.
pub fn install() -> io::Result<RawFd> {
    let reader = PIPE.install()?;
    // SAFETY: only this fixed atomic/errno-preserving write handler is
    // registered. PIPE permanently owns its nonblocking writer before the
    // handler can run; no callback, allocation, lock or unwind occurs there.
    unsafe {
        let _ = crate::unix::set_signal_handler(SIGHUP, handle_signal);
        let _ = crate::unix::set_signal_handler(SIGUSR1, handle_signal);
        let _ = crate::unix::set_signal_handler(SIGCHLD, handle_signal);
    }
    Ok(reader)
}

/// Wake the event loop after a worker completion or fixed signal callback.
pub fn wake() {
    PIPE.wake();
}

/// Drain queued wake bytes without changing the pending action.
pub fn drain() {
    PIPE.drain();
}

/// Consume the last HUP/USR1 action; SIGCHLD only wakes child reaping.
pub fn take_action() -> Option<Action> {
    match SIGNAL.swap(0, Ordering::SeqCst) {
        0 => None,
        SIGHUP => Some(Action::Hangup),
        _ => Some(Action::Stop),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal_pipe::tests::{deliver, isolated};

    #[test]
    fn saturated_pipe_keeps_signals_live_and_preserves_errno() {
        isolated(|| {
            let read = install().unwrap();
            assert_eq!(install().unwrap(), read, "registration must reuse its pipe");
            let reader = PIPE.saturate();
            for signal in [SIGCHLD, SIGHUP, SIGUSR1] {
                let (_, errno) = crate::unix::with_errno(22, || deliver(signal));
                assert_eq!(errno, 22);
            }
            assert_eq!(take_action(), Some(Action::Stop));
            assert_eq!(take_action(), None);
            deliver(SIGHUP);
            deliver(SIGCHLD);
            assert_eq!(take_action(), Some(Action::Hangup));
            drain();
            let mut byte = [0];
            assert_eq!(
                rustix::io::read(reader, &mut byte),
                Err(rustix::io::Errno::AGAIN)
            );
            wake();
            assert_eq!(rustix::io::read(reader, &mut byte).unwrap(), 1);
            assert_eq!(byte, [1]);
        });
    }
}
