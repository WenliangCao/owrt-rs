//! One executing hook plus one superseding snapshot. Upstream starts a new
//! sleeping child on every update. Use the driver's timing without
//! keeping a sleeping process or reusing an already-reaped PID.
use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

use crate::client::Action;
use crate::event::{Snapshot, View};
use crate::lease::Bindings;
use crate::wire::Time;

const SYNC: u64 = 10000;
const ACCUMULATE: u64 = 1000;
const GRACE: u64 = 1000;

#[derive(Clone, Copy)]
pub(crate) enum Timing {
    AwaitPeer,
    Accumulate,
    Immediate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Plan {
    action: Action,
    resume: Option<Action>,
    due: Time,
}
impl Plan {
    fn new(now: Time, next: Action, timing: Timing, previous: Option<Self>) -> Self {
        let mut action = next;
        let mut delay = match timing {
            Timing::AwaitPeer => SYNC,
            Timing::Accumulate => ACCUMULATE,
            Timing::Immediate => 0,
        };
        if let Some(old) = previous {
            delay = 0;
            if !next.resumes() {
                action = old.resume.unwrap_or(next)
            }
        }
        Self {
            action,
            resume: next.resumes().then_some(next),
            due: now.later(delay),
        }
    }
}
struct Waiting {
    plan: Plan,
    snapshot: Snapshot,
    withdrawn: Option<Bindings>,
    retries: u8,
}
struct Running {
    plan: Plan,
    /// Withdrawal this child has been given but not yet finished applying.
    withdrawn: Option<Bindings>,
    child: Child,
    stop: Stop,
}
enum Stop {
    None,
    Drain(Time),
    Grace(Time),
    Killed,
}
impl Running {
    fn terminate(&mut self, now: Time) {
        // Only this owner ever reaps this child. It therefore
        // cannot refer to a recycled PID even after a racing exit.
        let _ = owrt_platform::netifd::signal_child(self.child.id(), 15);
        self.stop = Stop::Grace(now.later(GRACE));
    }

    fn supersede(&mut self, now: Time, next: Action, withdrawal: bool) -> Option<Plan> {
        if matches!(self.stop, Stop::None | Stop::Drain(_)) {
            if self.plan.action == Action::Bound
                && matches!(
                    next,
                    Action::Router | Action::Updated | Action::Reconfigured
                )
            {
                // A launched bound may already have published the address.
                // A refresh must not inherit its teardown. Allow one shared
                // drain window for setup, but never delay a lease withdrawal.
                if next != Action::Router && withdrawal {
                    self.terminate(now);
                } else if matches!(self.stop, Stop::None) {
                    self.stop = Stop::Drain(now.later(ACCUMULATE));
                }
                return None;
            }
            self.terminate(now);
        }
        Some(self.plan)
    }
}
#[derive(Default)]
pub(crate) struct Hooks {
    active: Option<Running>,
    pending: Option<Waiting>,
}
fn launch(
    script: &str,
    device: &str,
    plan: Plan,
    view: View<'_>,
    withdrawn: Option<&Bindings>,
    now: Time,
) -> io::Result<Running> {
    // execv semantics: a relative hook is relative to the process directory,
    // never searched for in an inherited PATH.
    let mut command = if script.contains('/') {
        Command::new(script)
    } else {
        Command::new(std::path::Path::new(".").join(script))
    };
    command.arg0(script).args([device, plan.action.name()]);
    for (name, value) in view.env(now) {
        command.env(name.as_ref(), value);
    }
    Ok(Running {
        plan,
        withdrawn: withdrawn.cloned(),
        child: command.spawn()?,
        stop: Stop::None,
    })
}
impl Hooks {
    pub fn next(&self) -> Time {
        match &self.active {
            Some(Running {
                stop: Stop::Drain(deadline) | Stop::Grace(deadline),
                ..
            }) => *deadline,
            Some(_) => Time(u64::MAX),
            None => self.pending.as_ref().map_or(Time(u64::MAX), |q| q.plan.due),
        }
    }
    pub fn awaiting_launch(&self) -> bool {
        self.pending.is_some()
    }
    fn reap(&mut self, now: Time) -> io::Result<()> {
        if let Some(r) = &mut self.active {
            match r.child.try_wait() {
                Ok(Some(_)) => self.active = None,
                Err(e) if e.raw_os_error() == Some(10) => self.active = None, // ECHILD
                Err(e) if e.kind() == io::ErrorKind::Interrupted => (),
                Err(e) => return Err(e),
                Ok(None) => match r.stop {
                    Stop::Drain(deadline) if now >= deadline => r.terminate(now),
                    Stop::Grace(deadline) if now >= deadline => {
                        r.child.kill()?;
                        r.stop = Stop::Killed;
                    }
                    _ => (),
                },
            }
        }
        Ok(())
    }
    pub fn submit(
        &mut self,
        now: Time,
        action: Action,
        timing: Timing,
        view: View<'_>,
        script: &str,
        device: &str,
    ) -> io::Result<()> {
        self.reap(now)?;
        let pending = self.pending.take();
        // An RA says nothing about the DHCP lease. If it replaces a callback
        // that still owes a withdrawal, the replacement has to deliver it.
        // Scripts ignore an empty ra-updated and would keep the old lease.
        let withdrawn = if action == Action::Router {
            pending
                .as_ref()
                .and_then(|q| q.withdrawn.clone())
                .or_else(|| self.active.as_ref().and_then(|r| r.withdrawn.clone()))
        } else {
            view.withdrawn(now)
        };
        let running = self
            .active
            .as_mut()
            .and_then(|r| r.supersede(now, action, withdrawn.is_some()));
        let old = pending.map(|q| q.plan).or(running);
        let mut plan = Plan::new(now, action, timing, old);
        if plan.action == Action::Router && withdrawn.is_some() {
            plan.action = Action::Updated;
        }
        let view = view.or_withdrawn(withdrawn.as_ref());
        if self.active.is_none() && plan.due <= now {
            match launch(script, device, plan, view, withdrawn.as_ref(), now) {
                Ok(child) => {
                    self.active = Some(child);
                    return Ok(());
                }
                Err(e) => {
                    self.pending = Some(Waiting {
                        plan: Plan {
                            due: now.later(100),
                            ..plan
                        },
                        snapshot: view.snapshot(),
                        withdrawn,
                        retries: 1,
                    });
                    return Err(e);
                }
            }
        }
        self.pending = Some(Waiting {
            plan,
            snapshot: view.snapshot(),
            withdrawn,
            retries: 0,
        });
        Ok(())
    }
    pub fn service(&mut self, now: Time, script: &str, device: &str) -> io::Result<()> {
        self.reap(now)?;
        if self.active.is_some() || self.next() > now {
            return Ok(());
        }
        if let Some(mut pending) = self.pending.take() {
            match launch(
                script,
                device,
                pending.plan,
                pending.snapshot.view(),
                pending.withdrawn.as_ref(),
                now,
            ) {
                Ok(child) => self.active = Some(child),
                Err(e) => {
                    if pending.retries < 2 {
                        pending.plan.due = now.later(100 << pending.retries);
                        pending.retries += 1;
                        self.pending = Some(pending);
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
impl Hooks {
    // Wait on this fixture's direct child, not a wall-clock sleep or a PID poll.
    pub(crate) fn finish_test_child(&mut self) {
        if let Some(mut r) = self.active.take() {
            let status = r.child.wait().unwrap();
            assert!(status.success() || !matches!(r.stop, Stop::None));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{client::Client, config::Dhcp, encode::Identity, ra::RouterState};

    #[test]
    fn actual_custom_callback_sees_aged_snapshot_and_argv() {
        use crate::{config::RaPolicy, ra::Interface};
        use std::{fs, os::unix::fs::PermissionsExt};
        let tmp = std::env::temp_dir().join(format!("odhcp6c-hook-{}", std::process::id()));
        fs::create_dir(&tmp).unwrap();
        let hook = tmp.join("fixture hook");
        let result = tmp.join("fixture hook.out");
        fs::write(
            &hook,
            r#"#!/bin/sh
printf '%s\n' "$@" "$RA_ROUTES" "$RA_HOPLIMIT" > "$0.out"
"#,
        )
        .unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
        let script = hook.to_str().unwrap();
        let dhcp = Dhcp::default();
        let id = Identity::new("wan6", &dhcp, [2; 6], "fixture");
        let c = Client::new(Time(0), dhcp, id);
        let mut ra = RouterState::default();
        ra.receive(
            Time(0),
            "fe80::1".parse().unwrap(),
            255,
            &[134, 0, 0, 0, 64, 8, 7, 8, 0, 0, 0, 0, 0, 0, 0, 0],
            Interface {
                id: [1; 8],
                point_to_point: false,
            },
            RaPolicy::default(),
        )
        .unwrap();
        let mut hooks = Hooks::default();
        hooks
            .submit(
                Time(0),
                Action::Router,
                Timing::AwaitPeer,
                View::new(&c, &ra),
                script,
                "wan6",
            )
            .unwrap();
        ra.routes.clear();
        hooks.service(Time(9999), script, "wan6").unwrap();
        assert!(hooks.active.is_none());
        assert!(!result.exists());
        hooks.service(Time(10000), script, "wan6").unwrap();
        assert!(
            hooks
                .active
                .as_mut()
                .unwrap()
                .child
                .wait()
                .unwrap()
                .success()
        );
        hooks.service(Time(10001), script, "wan6").unwrap();
        assert!(hooks.active.is_none());
        assert_eq!(
            fs::read_to_string(&result).unwrap(),
            "wan6\nra-updated\n::/0,fe80::1,1790,384\n64\n"
        );
        // Same initial ordering as the C parent-branch probe. A bound
        // snapshot coalesced by an RA launches exactly the final child.
        fs::remove_file(&result).unwrap();
        hooks
            .submit(
                Time(11000),
                Action::Bound,
                Timing::AwaitPeer,
                View::new(&c, &ra),
                script,
                "wan6",
            )
            .unwrap();
        assert!(hooks.active.is_none());
        assert_eq!(hooks.next(), Time(21000));
        hooks
            .submit(
                Time(12000),
                Action::Router,
                Timing::Accumulate,
                View::new(&c, &ra),
                script,
                "wan6",
            )
            .unwrap();
        assert!(hooks.pending.is_none());
        assert!(
            hooks
                .active
                .as_mut()
                .unwrap()
                .child
                .wait()
                .unwrap()
                .success()
        );
        hooks.service(Time(12001), script, "wan6").unwrap();
        assert_eq!(fs::read_to_string(&result).unwrap(), "wan6\nbound\n\n64\n");
        assert!(hooks.active.is_none() && hooks.pending.is_none());
        fs::remove_dir_all(tmp).unwrap();
    }
    #[test]
    fn pairwise_preemption() {
        let all = [
            Action::Bound,
            Action::Informed,
            Action::Rebound,
            Action::Unbound,
            Action::Stopped,
            Action::Started,
            Action::Updated,
            Action::Router,
        ];
        for (i, &first) in all.iter().enumerate() {
            for (j, &next) in all.iter().enumerate() {
                let old = Plan::new(Time(0), first, Timing::AwaitPeer, None);
                let plan = Plan::new(Time(50), next, Timing::AwaitPeer, Some(old));
                assert_eq!(plan.action, if i < 5 && j >= 5 { first } else { next });
                assert_eq!(plan.due, Time(50));
                let third = Plan::new(Time(60), Action::Router, Timing::Accumulate, Some(plan));
                assert_eq!(third.action, if j < 5 { next } else { Action::Router });
            }
        }
    }
    #[test]
    fn failed_launch_has_finite_recovery() {
        let d = Dhcp::default();
        let id = Identity::new("wan6", &d, [2; 6], "fixture");
        let client = Client::new(Time(0), d, id);
        let ra = RouterState::default();
        let mut hooks = Hooks::default();
        let path = "/dev/null/does-not-exist";
        hooks
            .submit(
                Time(0),
                Action::Router,
                Timing::AwaitPeer,
                View::new(&client, &ra),
                path,
                "wan6",
            )
            .unwrap();
        assert_eq!(hooks.next(), Time(10000));
        assert!(hooks.service(Time(9999), path, "wan6").is_ok());
        for at in [10000, 10100, 10300] {
            assert!(hooks.service(Time(at), path, "wan6").is_err())
        }
        assert!(!hooks.awaiting_launch());
        assert_eq!(hooks.next(), Time(u64::MAX));
    }
}
