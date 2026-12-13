//! netifd's fixed signal dispositions and async-signal-safe wake pipe.
use std::io;
use std::os::fd::{AsRawFd, IntoRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

static CHILD_PIPE_W: AtomicI32 = AtomicI32::new(-1);
static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_exit_signal(number: i32) {
    EXIT_REQUESTED.store(true, Ordering::SeqCst);
    on_sigchld(number);
}

extern "C" fn on_sigchld(_number: i32) {
    crate::unix::wake(CHILD_PIPE_W.load(Ordering::Relaxed), 1);
}

pub struct ChildSignal {
    read: OwnedFd,
}
impl ChildSignal {
    pub fn install() -> io::Result<Self> {
        let (read, write) = rustix::pipe::pipe_with(
            rustix::pipe::PipeFlags::CLOEXEC | rustix::pipe::PipeFlags::NONBLOCK,
        )?;
        // As before, the handler's write descriptor lives until process exit.
        CHILD_PIPE_W.store(write.into_raw_fd(), Ordering::Relaxed);
        // Fixed atomic/self-pipe handlers; startup remains best-effort, as K.
        // SAFETY: this fixed handler only uses atomics and async-signal-safe syscalls.
        let _ = unsafe { crate::unix::set_signal_handler(17, on_sigchld) };
        for number in [2, 15, 10, 12] {
            // SAFETY: this fixed handler only uses atomics and async-signal-safe syscalls.
            let _ = unsafe { crate::unix::set_signal_handler(number, on_exit_signal) };
        }
        Ok(Self { read })
    }
    pub fn exit_requested(&self) -> bool {
        EXIT_REQUESTED.load(Ordering::SeqCst)
    }
    pub fn as_raw_fd(&self) -> i32 {
        self.read.as_raw_fd()
    }
    pub fn drain(&self) {
        let mut buffer = [0; 64];
        while matches!(rustix::io::read(&self.read, &mut buffer), Ok(n) if n > 0) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saturated_signal_pipe_preserves_errno() {
        let (reader, write) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::NONBLOCK).unwrap();
        let previous = CHILD_PIPE_W.swap(write.as_raw_fd(), Ordering::Relaxed);
        on_sigchld(17);
        let mut byte = [0];
        assert_eq!(rustix::io::read(&reader, &mut byte).unwrap(), 1);
        assert_eq!(byte, [1]);
        assert!(!EXIT_REQUESTED.load(Ordering::SeqCst));

        while rustix::io::write(&write, &[0; 4096]).is_ok() {}
        assert_eq!(
            rustix::io::write(&write, b"x"),
            Err(rustix::io::Errno::AGAIN)
        );
        let (_, observed) = crate::unix::with_errno(22, || on_sigchld(17));
        CHILD_PIPE_W.store(previous, Ordering::Relaxed);
        assert_eq!(observed, 22);
    }
}
