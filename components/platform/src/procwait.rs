//! One owner waits, decides timeout and reaps each direct child.
//!
//! A waiter must not free a PID while a separate timer can still signal it.
//! Do not combine this helper with a global waitpid(-1) reaper or any other
//! owner of this child. Keep that invariant even on the polling fallback.
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::process::{pidfd_open, Pid, PidfdFlags};
use std::io;
use std::process::{Child, ExitStatus};
use std::time::{Duration, Instant};

pub enum Outcome {
    Exited(ExitStatus),
    TimedOut,
}

/// Close piped stdin and wait up to the supplied budget. On expiry, kill
/// and reap before returning. Readiness is a hint, not proof of an exit.
pub fn wait(child: &mut Child, timeout: Duration) -> io::Result<Outcome> {
    let started = Instant::now();
    // Like Child::wait, close piped stdin before waiting for a reader to exit.
    drop(child.stdin.take());
    if let Some(status) = child.try_wait()? {
        return Ok(Outcome::Exited(status));
    }
    // Readiness is only a hint. Opening the descriptor neither reaps the
    // child nor hands signal authority to another thread.
    let mut watch = pidfd_open(Pid::from_child(child), PidfdFlags::empty()).ok();
    wait_until(
        child,
        timeout,
        || started.elapsed(),
        |remaining| {
            if let Some(ref fd) = watch {
                let mut events = [PollFd::new(fd, PollFlags::IN)];
                if let Ok(limit) = Timespec::try_from(remaining) {
                    match poll(&mut events, Some(&limit)) {
                        Ok(0) | Err(rustix::io::Errno::INTR) => return,
                        Ok(_) if events[0].revents().contains(PollFlags::IN) => return,
                        _ => {}
                    }
                }
                // Recheck the child before sleeping on a failed readiness backend.
                watch = None;
                return;
            }
            // Older kernels and descriptor pressure: retain the 50 ms fallback
            // but never add a whole tick after the caller's deadline.
            std::thread::sleep(remaining.min(Duration::from_millis(50)));
        },
    )
}

fn wait_until(
    child: &mut Child,
    timeout: Duration,
    elapsed: impl Fn() -> Duration,
    mut pause: impl FnMut(Duration),
) -> io::Result<Outcome> {
    loop {
        // If both exit and timeout are observable, collect the status. After
        // a negative probe, even an immediate exit retains its PID as a
        // zombie until this same owner waits. Never signal after a reap.
        if let Some(status) = child.try_wait()? {
            return Ok(Outcome::Exited(status));
        }
        let remaining = timeout.saturating_sub(elapsed());
        if remaining.is_zero() {
            let result = child.kill();
            child.wait()?;
            result?;
            return Ok(Outcome::TimedOut);
        }
        pause(remaining);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};

    fn reader() -> Child {
        Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn zero_budget_still_collects_completed_status_and_closes_piped_input() {
        let mut child = reader();
        let Outcome::Exited(first) = wait(&mut child, Duration::from_secs(3)).unwrap() else {
            panic!("reader did not observe EOF");
        };
        assert!(first.success());
        let Outcome::Exited(second) = wait(&mut child, Duration::ZERO).unwrap() else {
            panic!("a cached status takes precedence over timeout");
        };
        assert_eq!(first, second);
    }

    #[test]
    fn pending_at_expiry_is_reaped_on_the_same_handle_even_after_early_wakes() {
        // Keeping stdin open is the barrier. No sleeps or PID reuse required.
        let mut child = reader();
        let _held = child.stdin.take().unwrap();
        let elapsed = Cell::new(Duration::ZERO);
        let mut waits = vec![];
        let budget = Duration::from_millis(7);
        let outcome = wait_until(
            &mut child,
            budget,
            || elapsed.get(),
            |remaining| {
                waits.push(remaining.as_millis());
                elapsed.set(elapsed.get() + Duration::from_millis(3));
            },
        )
        .unwrap();
        let status = child.try_wait().unwrap().expect("wait cached the exit");
        assert_eq!(status.signal(), Some(9));
        assert!(matches!(outcome, Outcome::TimedOut));
        assert_eq!(waits, [7, 4, 1]);
    }

    #[test]
    fn exit_between_probe_and_deadline_wins_without_a_second_reaper() {
        use rustix::process::{waitid, WaitId, WaitIdOptions};
        let mut child = reader();
        let pid = Pid::from_child(&child);
        let mut release = child.stdin.take();
        let budget = Duration::from_millis(1);
        let elapsed = Cell::new(Duration::ZERO);
        let outcome = wait_until(
            &mut child,
            budget,
            || elapsed.get(),
            |remaining| {
                assert_eq!(remaining, budget);
                drop(release.take().unwrap());
                waitid(
                    WaitId::Pid(pid),
                    WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
                )
                .unwrap()
                .expect("reader exited without being reaped");
                elapsed.set(budget);
            },
        )
        .unwrap();
        let Outcome::Exited(status) = outcome else {
            panic!("discarded an observable exit at the deadline");
        };
        assert!(status.success());
        assert_eq!(child.try_wait().unwrap(), Some(status));
    }
}
