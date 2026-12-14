#![forbid(unsafe_code)]
//! Separate invocations share text, never an RNG, privileges or service state.

mod command;
mod mounts;
mod seed;
mod service;

use rustix::fs::{FileType, Mode, OFlags, fstat, major, minor, open};
use rustix::io::{Errno, Result};
use rustix::process::{DumpableBehavior, set_dumpable_behavior};
use std::io::{self, Write};
use std::os::fd::OwnedFd;

/// No source data or C pointers cross a failure boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Health {
    /// Upstream clock, self-test or power-up failure code.
    Initialization(i32),
    /// No collector could be created.
    Allocation,
    /// Failed health check or incomplete read. Nothing may be mixed.
    Read,
}

/// Dispatch one applet. The executable supplies only its fixed startup
/// operations. Never call into the collector for a seed or command read.
///
/// Supply the real checked collector and signal setup in the dedicated,
/// single-threaded applet process. Returns the CLI status; a successfully
/// started service waits for a signal. There is no injectable source on
/// any user-visible command line or configuration path.
pub fn run<'a>(
    mut args: impl Iterator<Item = &'a [u8]>,
    signals: fn() -> io::Result<()>,
    gather: fn(&mut [u8; 64]) -> std::result::Result<(), Health>,
) -> i32 {
    let Some(name) = args.next() else { return 1 };
    // no_main does not sanitize stdio. Check stdout before the first
    // file open. Do not lose command output into a substituted /dev/null.
    use owrt_platform::unix::{PollFd, poll_fds, write_fd};
    let mut stdio = [1, 2].map(|fd| PollFd {
        fd,
        ..PollFd::default()
    });
    const POLLNVAL: i16 = 32;
    if poll_fds(&mut stdio, 0).is_err() || stdio[0].revents & POLLNVAL != 0 {
        if stdio[0].revents & POLLNVAL != 0 {
            let _ = write_fd(2, b"write() failed: Bad file descriptor\n");
        }
        return 1;
    }
    // A caller may legitimately discard stderr. Keep fd 2 from being
    // reused by a later open of a source, seed or staging file.
    let _stderr = if stdio[1].revents & POLLNVAL != 0 {
        let Ok(null) = device("/dev/null", 3) else {
            return 1;
        };
        if rustix::stdio::dup2_stderr(&null).is_err() {
            return 1;
        }
        Some(null)
    } else {
        None
    };
    if set_dumpable_behavior(DumpableBehavior::NotDumpable).is_err() {
        let _ = writeln!(io::stderr(), "entropy: cannot suppress core dumps");
        return 1;
    }
    match name.rsplit(|&c| c == b'/').next() {
        Some(b"getrandom") => command::run(name, args),
        Some(b"urngd") => service::run(name, args, signals, gather),
        Some(b"urandom_seed") => seed::save(),
        Some(b"load-urandom-seed") => seed::load(),
        _ => {
            let _ = writeln!(io::stderr(), "entropy: unknown applet");
            1
        }
    }
}

/// A distinct marker type for each provenance. Neither Debug nor Clone:
/// there is no diagnostic format and wipes apply to the owned buffer only.
struct Secret<T, const N: usize> {
    bytes: [u8; N],
    source: std::marker::PhantomData<T>,
}
impl<T, const N: usize> Secret<T, N> {
    fn empty() -> Self {
        Self {
            bytes: [0; N],
            source: std::marker::PhantomData,
        }
    }
}
impl<T, const N: usize> Drop for Secret<T, N> {
    fn drop(&mut self) {
        owrt_platform::unix::wipe_bytes(&mut self.bytes);
    }
}

/// Check the opened descriptor, not a prior path lookup. No file creation.
fn device(path: &str, expected_minor: u32) -> Result<OwnedFd> {
    let fd = open(
        path,
        OFlags::WRONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY,
        Mode::empty(),
    )?;
    let st = fstat(&fd)?;
    if FileType::from_raw_mode(st.st_mode) != FileType::CharacterDevice
        || major(st.st_rdev) != 1
        || minor(st.st_rdev) != expected_minor
    {
        return Err(Errno::NODEV);
    }
    Ok(fd)
}

fn kmsg(line: std::fmt::Arguments<'_>) {
    if let Ok(fd) = device("/dev/kmsg", 11) {
        let _ = rustix::io::write(fd, line.to_string().as_bytes());
    }
}

fn fill(mut out: &mut [u8], mut read: impl FnMut(&mut [u8]) -> Result<usize>) -> Result<()> {
    while !out.is_empty() {
        match read(out) {
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error),
            Ok(n) if n != 0 && n <= out.len() => out = &mut out[n..],
            Ok(_) => return Err(Errno::IO),
        }
    }
    Ok(())
}

fn send(mut data: &[u8], mut write: impl FnMut(&[u8]) -> Result<usize>) -> Result<()> {
    while !data.is_empty() {
        match write(data) {
            Err(Errno::INTR) => continue,
            Err(error) => return Err(error),
            Ok(n) if n != 0 && n <= data.len() => data = &data[n..],
            Ok(_) => return Err(Errno::IO),
        }
    }
    Ok(())
}

enum KernelOutput {}

fn kernel_random(bytes: &mut [u8]) -> Result<usize> {
    // No weak/legacy fallback. At most 256 B per request: urandom-source
    // getrandom with flags=0 blocks until the CRNG is initialized.
    use rustix::rand::{GetRandomFlags, getrandom};
    let size = bytes.len().min(256);
    getrandom(&mut bytes[..size], GetRandomFlags::empty())
}
