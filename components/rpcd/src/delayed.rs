//! Delayed actions outlive rpcd's HUP re-exec, like rpcd's fork/sleep/exec.
//! Reap only our own PIDs: waitpid(-1) would race the exec worker's Child::wait.

use crate::session::Reply;
use owrt_ubus::status;
use std::ffi::CString;

// Separate from worker capacity: these children survive a HUP re-exec.
const MAX_DELAYED: usize = 8;

pub const REEXEC_ENV: &str = "OWRT_RPCD_DELAYED_PIDS";

#[derive(Default)]
pub struct Children {
    pids: Vec<i32>,
}

impl Children {
    /// Re-exec preserves parenthood, but not Rust memory. Carry only the PIDs
    /// through that exec, and remove the variable before spawning any work.
    pub fn inherit() -> std::io::Result<Self> {
        let saved = std::env::var(REEXEC_ENV).unwrap_or_default();
        let owner = owrt_platform::process_owner::ProcessOwner::acquire()?;
        owner.remove_var(std::ffi::OsStr::new(REEXEC_ENV))?;
        Ok(Self::from_saved(&saved))
    }

    fn from_saved(saved: &str) -> Self {
        // Even when upgrading from a version with more outstanding children,
        // never discard ownership. Only new admission is limited.
        let mut pids: Vec<i32> = saved
            .split(',')
            .filter_map(|p| p.parse().ok())
            .filter(|p| *p > 0)
            .collect();
        pids.sort_unstable();
        pids.dedup();
        Self { pids }
    }

    pub fn reexec_pids(&self) -> String {
        self.pids
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(",")
    }

    fn start(&mut self, fork: impl FnOnce() -> i32) -> Reply {
        if self.pids.len() >= MAX_DELAYED {
            return Reply::empty(status::UNKNOWN_ERROR);
        }
        let pid = fork();
        if pid <= 0 {
            return Reply::empty(status::UNKNOWN_ERROR);
        }
        self.pids.push(pid);
        Reply::empty(status::OK)
    }

    pub fn reboot(&mut self) -> Reply {
        self.start(owrt_platform::rpcd::delayed_reboot)
    }

    pub fn exec(&mut self, argv: &[&str]) -> Reply {
        let Ok(args) = argv
            .iter()
            .map(|a| CString::new(*a))
            .collect::<Result<Vec<_>, _>>()
        else {
            return Reply::empty(status::INVALID_ARGUMENT);
        };
        if args.is_empty() {
            return Reply::empty(status::INVALID_ARGUMENT);
        }
        self.start(|| owrt_platform::rpcd::delayed_exec(&args))
    }

    pub fn reap(&mut self) {
        self.pids.retain(|pid| {
            matches!(
                rustix::process::waitpid(
                    rustix::process::Pid::from_raw(*pid),
                    rustix::process::WaitOptions::NOHANG
                ),
                Ok(None) | Err(rustix::io::Errno::INTR)
            )
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_precedes_fork_and_survives_reexec() {
        let mut children = Children::default();
        assert_eq!(children.start(|| -1).code, status::UNKNOWN_ERROR);
        for n in 1..=MAX_DELAYED {
            assert_eq!(children.start(|| n as i32).code, status::OK);
        }
        let saved = children.reexec_pids();
        let mut children = Children::from_saved(&format!("{saved},1,0,999"));
        assert_eq!(children.reexec_pids(), format!("{saved},999"));
        for _ in 0..2 {
            assert_eq!(
                children.start(|| panic!("must not fork")).code,
                status::UNKNOWN_ERROR
            );
            children.pids.pop(); // model one waitpid completion
        }
        assert_eq!(children.start(|| 1000).code, status::OK);
        assert_eq!(children.pids.len(), MAX_DELAYED);
    }
}
