//! Two level-triggered inputs. Raw descriptor snapshots may contain -1, so
//! registration goes through the shared numeric-source epoll adapter. Only
//! the owned epoll is borrowed for waiting; failure keeps the poll backend.
use crate::readiness::{control, Control};
use crate::unix::PollFd;
use rustix::event::{epoll, Timespec};
use std::io;
use std::os::fd::{OwnedFd, RawFd};

pub struct Readiness(Backend);

enum Backend {
    Epoll(OwnedFd),
    Poll([PollFd; 2]),
}

impl Readiness {
    pub fn new(fds: [RawFd; 2]) -> Self {
        match register(fds) {
            Ok(epoll) => Self(Backend::Epoll(epoll)),
            Err(_) => Self(Backend::Poll(fds.map(|fd| PollFd {
                fd,
                events: 1, // POLLIN
                revents: 0,
            }))),
        }
    }

    pub fn uses_epoll(&self) -> bool {
        matches!(self.0, Backend::Epoll(_))
    }

    pub fn wait(&mut self, timeout: i32) -> io::Result<[bool; 2]> {
        match &mut self.0 {
            Backend::Epoll(epoll) => wait(epoll, timeout),
            Backend::Poll(poll) => {
                for fd in poll.iter_mut() {
                    fd.revents = 0;
                }
                crate::unix::poll_fds(poll, timeout)?;
                Ok(poll.each_ref().map(|fd| fd.revents != 0))
            }
        }
    }
}

fn register(fds: [RawFd; 2]) -> io::Result<OwnedFd> {
    let owned = epoll::create(epoll::CreateFlags::CLOEXEC)?;
    for (token, target) in fds.into_iter().enumerate() {
        let event = epoll::Event {
            flags: epoll::EventFlags::IN,
            data: epoll::EventData::new_u64(token as u64),
        };
        control(&owned, Control::Add, target, &event)?;
    }
    Ok(owned)
}

fn wait(epoll: &OwnedFd, timeout: i32) -> io::Result<[bool; 2]> {
    let mut events = [epoll::Event {
        flags: epoll::EventFlags::empty(),
        data: epoll::EventData::new_u64(0),
    }; 2];
    let limit = (timeout >= 0).then(|| Timespec {
        tv_sec: (timeout / 1000).into(),
        tv_nsec: ((timeout % 1000) * 1_000_000).into(),
    });
    // Return EINTR so the caller can reconsider signals and timers.
    let count = epoll::wait(epoll, &mut events[..], limit.as_ref())?;
    let mut ready = [false; 2];
    for event in &events[..count] {
        let token = event.data;
        if let Some(slot) = ready.get_mut(token.u64() as usize) {
            *slot = true;
        }
    }
    Ok(ready)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::net::UnixStream;

    #[test]
    fn level_readiness_remains_until_consumed_and_reports_closure() {
        let (mut a, mut send_a) = UnixStream::pair().unwrap();
        let (b, mut send_b) = UnixStream::pair().unwrap();
        let mut readiness = Readiness::new([a.as_raw_fd(), b.as_raw_fd()]);
        assert!(readiness.uses_epoll());
        assert_eq!(readiness.wait(0).unwrap(), [false, false]);
        send_a.write_all(b"x").unwrap();
        assert_eq!(readiness.wait(100).unwrap(), [true, false]);
        assert_eq!(readiness.wait(0).unwrap(), [true, false]);
        a.read_exact(&mut [0]).unwrap();
        assert_eq!(readiness.wait(0).unwrap(), [false, false]);
        send_b.write_all(b"x").unwrap();
        assert_eq!(readiness.wait(100).unwrap(), [false, true]);
        drop(send_a);
        assert_eq!(readiness.wait(100).unwrap(), [true, true]);
    }

    #[test]
    fn failed_registration_keeps_poll_fallback() {
        let (mut a, mut send) = UnixStream::pair().unwrap();
        let mut readiness = Readiness::new([a.as_raw_fd(), -1]);
        assert!(!readiness.uses_epoll());
        assert_eq!(readiness.wait(0).unwrap(), [false, false]);
        send.write_all(b"x").unwrap();
        assert_eq!(readiness.wait(100).unwrap(), [true, false]);
        assert_eq!(readiness.wait(0).unwrap(), [true, false]);
        a.read_exact(&mut [0]).unwrap();
        assert_eq!(readiness.wait(0).unwrap(), [false, false]);
    }
}
