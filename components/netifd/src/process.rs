//! Supervised child processes.
//!
//! netifd starts both the protocol scripts and the protocol helpers itself and
//! keeps their pids, so it knows when a helper dies. `dhcp.sh` never starts
//! `udhcpc` — it hands argv and env to netifd through `notify_proto` action 1
//! (see docs/contracts/netifd-proto-shell.md). Anything that backgrounded the
//! helper from the shell instead would leave netifd blind to its exit.
//!
//! Two deliberate differences from `netifd_start_process`, both recorded in the
//! contract:
//!
//!   * The C points stdin, stdout and stderr at one pipe it reads. Here stdout
//!     and stderr are separate pipes and stdin is /dev/null. Script output
//!     still reaches the log; a script that read stdin would see EOF rather
//!     than a pipe, and none of the handlers on this device do.
//!
//! Output is read line by line while the child runs, as `netifd_process_cb`
//! does. Waiting for exit instead is not an option: `udhcpc -f -t 0` never
//! exits, so everything `dhcp.script` printed -- including its errors -- would
//! sit unread in the pipe, and a full pipe would then block the helper.
//!   * Children are reaped by polling `try_wait` from the event loop rather
//!     than from a SIGCHLD handler, so an exit is noticed within one loop
//!     iteration instead of immediately.

use std::io::{self, Read};
use std::os::fd::AsFd;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

// Killed children may still be in uninterruptible kernel sleep. Keep their
// handles until a later SIGCHLD/tick can reap them; never wait in the event loop
// and never use waitpid(-1), which would steal another active slot's status.
static RETIRED: Mutex<Vec<Child>> = Mutex::new(Vec::new());

pub fn reap_retired() {
    RETIRED
        .lock()
        .expect("retired child list lock poisoned")
        .retain_mut(|child| matches!(child.try_wait(), Ok(None)));
}

/// One supervised child. Dropping this does NOT kill the child; call `kill`.
/// How much of a child's output one poll round will take. A child that
/// outruns the loop leaves the rest in the pipe for the next round.
const READ_BUDGET: usize = 256 * 1024;

/// The cap on output held while waiting for a newline.
const PARTIAL_MAX: usize = 256 * 1024;

pub struct Process {
    child: Child,
    argv0: String,
    /// Output read but not yet ending in a newline.
    partial: String,
    // The automatic teardown signal belongs to this child, not its slot.
    stop_requested: bool,
}

impl Process {
    /// `netifd_start_process`: exec `argv`, with `env` added on top of the
    /// inherited environment (the C uses `putenv`, which does not clear), and
    /// with a working directory — `fchdir(proc->dir_fd)`. The
    /// protocol scripts source `../netifd-proto.sh`, so running one without
    /// this fails on its seventh line and still exits 0.
    pub fn start_in(
        argv: &[String],
        env: &[(String, String)],
        dir: Option<&str>,
    ) -> io::Result<Self> {
        let Some((cmd, args)) = argv.split_first() else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty argv"));
        };
        let mut c = Command::new(cmd);
        c.args(args)
            .envs(env.iter().map(|(k, v)| (k.clone(), v.clone())))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(d) = dir {
            c.current_dir(d);
        }
        let child = c.spawn()?;
        // Preserve the existing best-effort nonblocking setup.
        for fd in [
            child.stdout.as_ref().map(AsFd::as_fd),
            child.stderr.as_ref().map(AsFd::as_fd),
        ]
        .into_iter()
        .flatten()
        {
            if let Ok(flags) = rustix::fs::fcntl_getfl(fd) {
                let _ = rustix::fs::fcntl_setfl(fd, flags | rustix::fs::OFlags::NONBLOCK);
            }
        }
        Ok(Self {
            child,
            argv0: cmd.clone(),
            partial: String::new(),
            stop_requested: false,
        })
    }

    /// Complete lines the child has printed since the last call. Partial
    /// output is held back until its newline arrives, so a line is never
    /// logged in halves.
    pub fn poll_lines(&mut self) -> Vec<String> {
        let fresh = self.read_available();
        self.partial.push_str(&fresh);
        let mut lines: Vec<String> = Vec::new();
        while let Some(nl) = self.partial.find('\n') {
            let line = self.partial[..nl].to_string();
            self.partial.drain(..nl + 1);
            if !line.trim().is_empty() {
                lines.push(line);
            }
        }
        // A child that writes without ever sending a newline must not grow
        // this buffer without limit. Past the cap the oldest half goes and the
        // loss is reported, which is a bounded lie rather than an unbounded
        // one -- draining the pipe is what keeps the child from deadlocking,
        // and that has to keep happening whatever it writes.
        if self.partial.len() > PARTIAL_MAX {
            let cut = self.partial.len() - PARTIAL_MAX / 2;
            let cut = (cut..=self.partial.len())
                .find(|i| self.partial.is_char_boundary(*i))
                .unwrap_or(self.partial.len());
            self.partial.drain(..cut);
            lines.push(format!("[{cut} bytes of unterminated output dropped]"));
        }
        lines
    }

    /// Read what is buffered in either pipe right now, up to a budget.
    ///
    /// The budget matters: a child writing faster than the loop reads would
    /// otherwise keep this function going and nothing else in the daemon would
    /// run. Whatever is left stays in the pipe for the next round, which still
    /// keeps the child unblocked.
    fn read_available(&mut self) -> String {
        let mut out = String::new();
        let mut budget = READ_BUDGET;
        for pipe in [
            self.child.stdout.as_mut().map(|p| p as &mut dyn Read),
            self.child.stderr.as_mut().map(|p| p as &mut dyn Read),
        ]
        .into_iter()
        .flatten()
        {
            let mut buf = [0u8; 4096];
            while budget > 0 {
                match pipe.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        out.push_str(&String::from_utf8_lossy(&buf[..n]));
                        budget = budget.saturating_sub(n);
                    }
                    // WouldBlock is the normal "nothing more for now"; any
                    // other error means this pipe is done.
                    Err(_) => break,
                }
            }
        }
        out
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn argv0(&self) -> &str {
        &self.argv0
    }

    /// `Some(status)` once it has exited, `None` while it runs.
    pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
        Ok(self.child.try_wait()?.map(|s| s.code().unwrap_or(-1)))
    }

    /// Everything left in the pipes, including a last line with no newline.
    /// Called once the child has exited, so the pipes are at EOF.
    pub fn drain_output(&mut self) -> String {
        let rest = self.read_available();
        let mut out = std::mem::take(&mut self.partial);
        out.push_str(&rest);
        out
    }

    /// Send a signal. `signal > 31` becomes SIGTERM, as
    /// `proto_shell_kill_command` does.
    pub fn signal(&self, sig: u32) -> io::Result<()> {
        let sig = effective_signal(sig);
        owrt_platform::netifd::signal_child(self.child.id(), sig)
    }

    /// `netifd_kill_process`: SIGKILL, without a blocking wait. Called before starting a new
    /// process in the same slot, on a teardown deadline, and when the daemon
    /// exits. It was SIGTERM + a blocking `wait()` until R81 F09: a child that
    /// ignores SIGTERM then held the whole daemon, where the C's kill cannot be
    /// ignored and returns at once.
    pub fn terminate(mut self) {
        let _ = self.signal(SIGKILL as u32);
        if matches!(self.child.try_wait(), Ok(None)) {
            self.child.stdout.take();
            self.child.stderr.take();
            RETIRED
                .lock()
                .expect("retired child list lock poisoned")
                .push(self.child);
        }
    }
}

pub const SIGTERM: i32 = 15;
pub const SIGKILL: i32 = 9;

fn effective_signal(sig: u32) -> i32 {
    if sig > 31 {
        SIGTERM
    } else {
        sig as i32
    }
}

#[derive(Default)]
enum Occupant {
    #[default]
    Empty,
    Live(Process),
    // Rust observes exec failure synchronously. A shell protocol script, unlike
    // a helper, needs an exit-127 equivalent on the next loop turn.
    FailedScript,
}

/// A replacement or timeout invalidates the previous completion, even when
/// there was no child PID.
#[derive(Default)]
pub struct Slot {
    occupant: Occupant,
}

impl Slot {
    pub fn is_running(&self) -> bool {
        matches!(self.occupant, Occupant::Live(_))
    }

    pub fn pid(&self) -> Option<u32> {
        match &self.occupant {
            Occupant::Live(p) => Some(p.pid()),
            _ => None,
        }
    }

    pub fn start_script(
        &mut self,
        argv: &[String],
        env: &[(String, String)],
        dir: &str,
    ) -> io::Result<()> {
        self.start_in(argv, env, dir).inspect_err(|_| {
            self.occupant = Occupant::FailedScript;
        })
    }

    pub fn take_script_failure(&mut self) -> bool {
        if matches!(self.occupant, Occupant::FailedScript) {
            self.occupant = Occupant::Empty;
            true
        } else {
            false
        }
    }

    /// Notify action 2 always forwards explicit signals. TERM/KILL also
    /// consume the once-only automatic stop; non-terminal signals do not.
    pub fn signal_helper(&mut self, sig: u32) -> io::Result<()> {
        if matches!(effective_signal(sig), SIGTERM | SIGKILL) {
            self.claim_stop();
        }
        self.signal(sig)
    }

    pub fn claim_stop(&mut self) -> bool {
        match &mut self.occupant {
            Occupant::Live(p) => !std::mem::replace(&mut p.stop_requested, true),
            _ => false,
        }
    }

    /// Start a process here, terminating whatever was in the slot first.
    pub fn start(&mut self, argv: &[String], env: &[(String, String)]) -> io::Result<()> {
        self.start_in(argv, env, "")
    }

    /// The same, in `dir`. An empty `dir` inherits ours.
    pub fn start_in(
        &mut self,
        argv: &[String],
        env: &[(String, String)],
        dir: &str,
    ) -> io::Result<()> {
        self.terminate();
        let d = if dir.is_empty() { None } else { Some(dir) };
        self.occupant = Occupant::Live(Process::start_in(argv, env, d)?);
        Ok(())
    }

    pub fn signal(&self, sig: u32) -> io::Result<()> {
        match &self.occupant {
            Occupant::Live(p) => p.signal(sig),
            _ => Ok(()),
        }
    }

    pub fn terminate(&mut self) {
        if let Occupant::Live(p) = std::mem::take(&mut self.occupant) {
            p.terminate();
        }
    }

    /// Lines a running child has printed, for the log.
    pub fn poll_lines(&mut self) -> Vec<String> {
        match &mut self.occupant {
            Occupant::Live(p) => p.poll_lines(),
            _ => Vec::new(),
        }
    }

    /// Poll for exit. Returns `(argv0, status, output)` once, then nothing.
    pub fn reap(&mut self) -> Option<(String, i32, String)> {
        let Occupant::Live(p) = &mut self.occupant else {
            return None;
        };
        match p.try_wait() {
            Ok(Some(status)) => {
                let out = p.drain_output();
                let name = p.argv0().to_string();
                self.occupant = Occupant::Empty;
                Some((name, status, out))
            }
            Ok(None) => None,
            Err(e) => {
                let name = p.argv0().to_string();
                self.occupant = Occupant::Empty;
                Some((name, -1, format!("wait failed: {e}")))
            }
        }
    }
}

pub use owrt_platform::netifd::ChildSignal;

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Vec<String> {
        vec!["/bin/sh".into(), "-c".into(), script.into()]
    }

    fn wait_stopped(pid: u32) {
        use rustix::process::{waitid, Pid, WaitId, WaitIdOptions};
        let pid = Pid::from_raw(pid as i32).expect("spawned child pid");
        waitid(
            WaitId::Pid(pid),
            WaitIdOptions::STOPPED | WaitIdOptions::NOWAIT,
        )
        .unwrap()
        .expect("child reached the synchronization point");
    }

    #[test]
    fn only_a_failed_script_owes_a_callback_and_replacement_cancels_it() {
        let mut slot = Slot::default();
        slot.start(&[], &[]).unwrap_err();
        assert!(!slot.take_script_failure());
        for case in 0..4 {
            slot.start_script(&[], &[], "").unwrap_err();
            assert!(!slot.is_running());
            assert_eq!(slot.pid(), None);
            assert!(slot.reap().is_none());
            match case {
                0 => assert!(slot.take_script_failure()),
                1 => slot.terminate(),
                2 => {
                    slot.start(&[], &[]).unwrap_err();
                }
                _ => slot.start_script(&sh("exit 0"), &[], "").unwrap(),
            }
            assert!(!slot.take_script_failure());
        }
        slot.terminate();
    }

    #[test]
    fn helper_stop_is_reset_only_by_replacement() {
        let mut slot = Slot::default();
        assert!(!slot.claim_stop());
        for signal in [0, SIGTERM as u32, SIGKILL as u32, 32, u32::MAX] {
            slot.start(&sh("exit 0"), &[]).unwrap();
            let _ = slot.signal_helper(signal);
            assert_eq!(slot.claim_stop(), signal == 0);
            assert!(!slot.claim_stop());
        }
        slot.terminate();
        assert!(!slot.claim_stop());
    }

    #[test]
    fn a_process_reports_its_exit_status_once() {
        let mut s = Slot::default();
        s.start(&sh("exit 3"), &[]).unwrap();
        assert!(s.is_running());
        let mut got = None;
        for _ in 0..200 {
            if let Some(r) = s.reap() {
                got = Some(r);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (_, status, _) = got.expect("the process never exited");
        assert_eq!(status, 3);
        // reaped once, and the slot is empty afterwards
        assert!(!s.is_running());
        assert!(s.reap().is_none());
    }

    #[test]
    fn output_reaches_the_caller() {
        let mut s = Slot::default();
        s.start(&sh("echo out; echo err >&2"), &[]).unwrap();
        let mut out = String::new();
        for _ in 0..200 {
            if let Some((_, _, o)) = s.reap() {
                out = o;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(out.contains("out"), "{out:?}");
        assert!(out.contains("err"), "{out:?}");
    }

    #[test]
    fn the_environment_is_added_not_replaced() {
        let mut s = Slot::default();
        // PATH is inherited, MYVAR is added
        s.start(
            &sh("test -n \"$PATH\" && echo \"$MYVAR\""),
            &[("MYVAR".into(), "set".into())],
        )
        .unwrap();
        let mut out = String::new();
        for _ in 0..200 {
            if let Some((_, _, o)) = s.reap() {
                out = o;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(out.contains("set"), "{out:?}");
    }

    #[test]
    fn starting_in_an_occupied_slot_replaces_the_occupant() {
        let mut s = Slot::default();
        s.start(&sh("sleep 30"), &[]).unwrap();
        let first = s.pid().unwrap();
        s.start(&sh("sleep 30"), &[]).unwrap();
        let second = s.pid().unwrap();
        assert_ne!(first, second);
        s.terminate();
        assert!(!s.is_running());
    }

    #[test]
    fn a_signal_above_31_becomes_sigterm() {
        let mut s = Slot::default();
        s.start(&sh("sleep 30"), &[]).unwrap();
        // ~0u32 is what proto_shell_kill_command starts with when no signal
        // is given; it must not be passed to kill(2) as-is
        s.signal(u32::MAX).unwrap();
        let mut status = None;
        for _ in 0..300 {
            if let Some((_, st, _)) = s.reap() {
                status = Some(st);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // killed by a signal: no exit code, so our -1 stand-in
        assert_eq!(status, Some(-1));
    }

    #[test]
    fn terminate_is_bounded_even_when_the_child_ignores_sigterm() {
        // R81 F09: `netifd_kill_process` uses SIGKILL. A helper that traps TERM
        // (or is stuck in D state) must not hold the event loop.
        let mut s = Slot::default();
        s.start(&sh("trap '' TERM; kill -STOP $$; exec sleep 30"), &[])
            .unwrap();
        let pid = s.pid().unwrap();
        wait_stopped(pid);
        let t = std::time::Instant::now();
        s.terminate();
        assert!(
            t.elapsed() < std::time::Duration::from_millis(500),
            "took {:?}",
            t.elapsed()
        );
        assert!(!s.is_running());
        for _ in 0..200 {
            reap_retired();
            if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("terminated child {pid} was not reaped");
    }

    #[test]
    fn an_empty_argv_is_refused_rather_than_spawned() {
        let mut s = Slot::default();
        assert!(s.start(&[], &[]).is_err());
        assert!(!s.is_running());
    }

    #[test]
    fn output_is_readable_while_the_child_still_runs() {
        let mut s = Slot::default();
        // the shape that matters: a helper that prints and then keeps running,
        // like `udhcpc -f -t 0` after dhcp.script has reported a lease
        s.start(&sh("echo early; echo late >&2; sleep 30"), &[])
            .unwrap();
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..300 {
            seen.extend(s.poll_lines());
            if seen.len() >= 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s.is_running(), "the child must not have to exit first");
        assert!(seen.iter().any(|l| l == "early"), "{seen:?}");
        assert!(seen.iter().any(|l| l == "late"), "{seen:?}");
        s.terminate();
    }

    #[test]
    fn a_partial_line_is_held_back_until_its_newline() {
        let mut s = Slot::default();
        s.start(
            &sh("printf half; kill -STOP $$; printf 'done\n'; exec sleep 30"),
            &[],
        )
        .unwrap();
        wait_stopped(s.pid().unwrap());
        assert!(
            s.poll_lines().is_empty(),
            "an unterminated line must stay buffered"
        );
        s.signal(18).unwrap(); // SIGCONT: release the writer after checking the prefix.
                               // "half" alone must never be logged as a line of its own
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..200 {
            for l in s.poll_lines() {
                assert_eq!(l, "halfdone", "a line was logged in halves: {l:?}");
                seen.push(l);
            }
            if !seen.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(seen, vec!["halfdone".to_string()]);
        s.terminate();
    }

    #[test]
    fn a_working_directory_is_honoured() {
        let mut s = Slot::default();
        s.start_in(&sh("pwd"), &[], "/tmp").unwrap();
        let mut out = String::new();
        for _ in 0..200 {
            if let Some((_, _, o)) = s.reap() {
                out = o;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // the proto scripts source ../netifd-proto.sh, so this is load-bearing
        assert!(out.trim().ends_with("tmp"), "{out:?}");
    }
}
