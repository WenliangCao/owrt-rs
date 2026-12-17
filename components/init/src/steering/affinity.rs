//! Translate a steering mask to the native CPU set without a taskset
//! subprocess. This entry is also exercised on a disposable guest child.

use rustix::process::Pid;
use rustix::thread::{CpuSet, sched_setaffinity};
use std::io::{self, Error};

pub fn bind(pid: i32, mask: u64) -> io::Result<()> {
    let pid = Pid::from_raw(pid)
        .filter(|_| pid > 0)
        .ok_or_else(|| Error::other("expected an explicit positive pid"))?;
    let mut set = CpuSet::new();
    for i in 0..64 {
        if mask & (1 << i) != 0 {
            set.set(i);
        }
    }
    sched_setaffinity(Some(pid), &set)?;
    Ok(())
}
