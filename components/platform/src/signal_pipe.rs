//! Lifetime of a daemon's one wake pipe. Installation publishes the numeric
//! writer only after both nonblocking ends are permanently owned. A handler
//! must never touch OnceLock, allocate, wait for initialization or unwind.
use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::OnceLock;

pub(crate) struct SignalPipe {
    ends: OnceLock<Result<(OwnedFd, OwnedFd), i32>>,
    writer: AtomicI32,
    byte: u8,
}

impl SignalPipe {
    pub(crate) const fn new(byte: u8) -> Self {
        Self {
            ends: OnceLock::new(),
            writer: AtomicI32::new(-1),
            byte,
        }
    }

    pub(crate) fn install(&'static self) -> io::Result<RawFd> {
        let pipe = self.ends.get_or_init(|| {
            use rustix::pipe::{pipe_with, PipeFlags};
            pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK).map_err(|e| e.raw_os_error())
        });
        let (reader, writer) = pipe
            .as_ref()
            .map_err(|code| io::Error::from_raw_os_error(*code))?;
        self.writer.store(writer.as_raw_fd(), Ordering::SeqCst);
        Ok(reader.as_raw_fd())
    }

    pub(crate) fn wake(&self) {
        crate::unix::wake(self.writer.load(Ordering::SeqCst), self.byte);
    }

    pub(crate) fn drain(&self) {
        if let Some(Ok((reader, _))) = self.ends.get() {
            let mut bytes = [0; 64];
            while matches!(rustix::io::read(reader, &mut bytes), Ok(n) if n != 0) {}
        }
    }

    #[cfg(test)]
    pub(crate) fn saturate(&self) -> &OwnedFd {
        let (reader, writer) = self.ends.get().unwrap().as_ref().unwrap();
        for fd in [reader, writer] {
            assert!(rustix::fs::fcntl_getfl(fd)
                .unwrap()
                .contains(rustix::fs::OFlags::NONBLOCK));
            assert!(rustix::io::fcntl_getfd(fd)
                .unwrap()
                .contains(rustix::io::FdFlags::CLOEXEC));
        }
        while rustix::io::write(writer, &[0; 4096]).is_ok() {}
        assert_eq!(
            rustix::io::write(writer, b"x"),
            Err(rustix::io::Errno::AGAIN)
        );
        reader
    }
}
