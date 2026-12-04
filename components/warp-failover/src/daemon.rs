use crate::config::Config;
use crate::net::NetControl;
use crate::probe::Prober;
use crate::state::{Action, FailoverMachine, ForceOverride, Mode};
use crate::syslog::Logger;
use std::io;
use std::time::Duration;

pub struct Daemon<P, N, L> {
    pub config: Config,
    pub machine: FailoverMachine,
    pub prober: P,
    pub net: N,
    pub logger: L,
}

impl<P: Prober, N: NetControl, L: Logger> Daemon<P, N, L> {
    pub fn new(config: Config, prober: P, net: N, logger: L) -> Self {
        let machine = FailoverMachine::new(
            config.normal_interval,
            config.suspect_interval,
            config.warp_interval,
            config.bad_max_reachable,
            config.good_min_reachable,
            config.bad_rounds,
            config.good_rounds,
        );
        Self {
            config,
            machine,
            prober,
            net,
            logger,
        }
    }

    /// Perform one probe/decision round. This method deliberately performs no
    /// sleeping, so tests and the owner loop control time explicitly.
    pub fn step_once(&mut self, force: ForceOverride) -> io::Result<Duration> {
        if !self.net.tunnel_is_up() {
            if let Err(error) = self.net.ensure_tunnel_up() {
                self.logger.log(&format!("tunnel setup failed: {error}"));
            }
        }

        if force != ForceOverride::Auto {
            let previous = self.machine.clone();
            let action = self.machine.on_force(force);
            if let Err(error) = self.apply(action) {
                self.machine = previous;
                return Err(error);
            }
            return Ok(match self.machine.mode() {
                Mode::Warp => self.config.warp_interval,
                Mode::Native => self.config.normal_interval,
            });
        }

        let report = self
            .prober
            .probe(&self.config.targets, self.config.probe_timeout);
        let previous = self.machine.clone();
        let decision = self
            .machine
            .on_probe(report.reachable_count(), report.total());
        if let Err(error) = self.apply(decision.action) {
            self.machine = previous;
            return Err(error);
        }
        Ok(decision.next_wait)
    }

    fn apply(&mut self, action: Action) -> io::Result<()> {
        match action {
            Action::Stay => Ok(()),
            Action::SwitchToWarp(reason) => {
                self.net.activate_warp()?;
                self.logger.log(&format!("switched to WARP ({reason})"));
                Ok(())
            }
            Action::SwitchToNative(reason) => {
                self.net.deactivate_warp()?;
                self.logger
                    .log(&format!("switched to native IPv4 ({reason})"));
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::{ProbeReport, TargetOutcome};
    use std::cell::RefCell;
    use std::net::SocketAddrV4;
    use std::rc::Rc;

    #[derive(Clone)]
    struct MockProber {
        rounds: Rc<RefCell<Vec<usize>>>,
    }
    impl Prober for MockProber {
        fn probe(&self, targets: &[SocketAddrV4], _timeout: Duration) -> ProbeReport {
            let reachable = self.rounds.borrow_mut().remove(0);
            ProbeReport {
                outcomes: targets
                    .iter()
                    .enumerate()
                    .map(|(index, target)| TargetOutcome {
                        target: *target,
                        reachable: index < reachable,
                        rtt_ms: 1,
                    })
                    .collect(),
            }
        }
    }

    #[derive(Clone, Default)]
    struct MockNet {
        calls: Rc<RefCell<Vec<&'static str>>>,
        tunnel_down: Rc<RefCell<bool>>,
        fail_warp: Rc<RefCell<bool>>,
    }
    impl NetControl for MockNet {
        fn tunnel_is_up(&self) -> bool {
            !*self.tunnel_down.borrow()
        }
        fn ensure_tunnel_up(&self) -> io::Result<()> {
            self.calls.borrow_mut().push("ensure");
            *self.tunnel_down.borrow_mut() = false;
            Ok(())
        }
        fn is_warp_active(&self) -> io::Result<bool> {
            Ok(false)
        }
        fn activate_warp(&self) -> io::Result<()> {
            self.calls.borrow_mut().push("warp");
            if std::mem::replace(&mut *self.fail_warp.borrow_mut(), false) {
                return Err(io::Error::other("injected warp failure"));
            }
            Ok(())
        }
        fn deactivate_warp(&self) -> io::Result<()> {
            self.calls.borrow_mut().push("native");
            Ok(())
        }
        fn cleanup(&self) -> io::Result<()> {
            self.calls.borrow_mut().push("cleanup");
            Ok(())
        }
        fn wg_latest_handshakes(&self) -> io::Result<String> {
            Ok(String::new())
        }
    }

    #[derive(Clone, Default)]
    struct MockLog {
        lines: Rc<RefCell<Vec<String>>>,
    }
    impl Logger for MockLog {
        fn log(&mut self, message: &str) {
            self.lines.borrow_mut().push(message.to_string());
        }
    }

    fn fixture(rounds: Vec<usize>) -> Daemon<MockProber, MockNet, MockLog> {
        let config = Config::default();
        Daemon::new(
            config,
            MockProber {
                rounds: Rc::new(RefCell::new(rounds)),
            },
            MockNet::default(),
            MockLog::default(),
        )
    }

    #[test]
    fn tunnel_is_ensured_only_when_down() {
        let mut daemon = fixture(vec![4, 4]);
        *daemon.net.tunnel_down.borrow_mut() = true;
        daemon.step_once(ForceOverride::Auto).unwrap();
        assert_eq!(daemon.net.calls.borrow().as_slice(), ["ensure"]);
        daemon.step_once(ForceOverride::Auto).unwrap();
        assert_eq!(daemon.net.calls.borrow().as_slice(), ["ensure"]);
    }

    #[test]
    fn transient_bad_rounds_do_not_switch_but_persistent_bad_rounds_do() {
        let mut daemon = fixture(vec![2, 3, 2, 2, 2]);
        daemon.step_once(ForceOverride::Auto).unwrap();
        daemon.step_once(ForceOverride::Auto).unwrap();
        assert!(!daemon.net.calls.borrow().contains(&"warp"));
        daemon.step_once(ForceOverride::Auto).unwrap();
        daemon.step_once(ForceOverride::Auto).unwrap();
        assert!(!daemon.net.calls.borrow().contains(&"warp"));
        daemon.step_once(ForceOverride::Auto).unwrap();
        assert!(daemon.net.calls.borrow().contains(&"warp"));
    }

    #[test]
    fn force_actions_and_cleanup_are_explicit() {
        let mut daemon = fixture(vec![]);
        daemon.step_once(ForceOverride::ForceOn).unwrap();
        daemon.step_once(ForceOverride::ForceOff).unwrap();
        daemon.net.cleanup().unwrap();
        assert_eq!(
            daemon.net.calls.borrow().as_slice(),
            ["warp", "native", "cleanup"]
        );
    }
    #[test]
    fn failed_switch_restores_machine_and_retries_next_round() {
        let mut daemon = fixture(vec![2, 2, 2, 2, 2, 2]);
        *daemon.net.fail_warp.borrow_mut() = true;
        daemon.step_once(ForceOverride::Auto).unwrap();
        daemon.step_once(ForceOverride::Auto).unwrap();
        assert!(daemon.step_once(ForceOverride::Auto).is_err());
        assert_eq!(daemon.machine.mode(), Mode::Native);
        assert_eq!(
            daemon
                .net
                .calls
                .borrow()
                .iter()
                .filter(|call| **call == "warp")
                .count(),
            1
        );
        assert!(daemon.step_once(ForceOverride::Auto).is_ok());
        assert_eq!(daemon.machine.mode(), Mode::Warp);
        assert_eq!(
            daemon
                .net
                .calls
                .borrow()
                .iter()
                .filter(|call| **call == "warp")
                .count(),
            2
        );
    }
}
