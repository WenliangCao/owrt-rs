use crate::Result;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::os::fd::AsFd;
use std::time::Duration;

pub fn wait(fds: &mut [PollFd<'_>], timeout: Option<Duration>) -> Result<()> {
    let t = timeout.map(|duration| Timespec {
        tv_sec: duration.as_secs().min(i64::MAX as u64) as i64,
        tv_nsec: i64::from(duration.subsec_nanos()),
    });
    match poll(fds, t.as_ref()) {
        Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
        Err(e) => Err(e.into()),
    }
}
pub fn pause(fd: &impl AsFd, duration: Duration) -> Result<()> {
    wait(&mut [PollFd::new(fd, PollFlags::IN)], Some(duration))
}
