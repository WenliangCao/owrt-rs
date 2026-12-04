use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Native,
    Warp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    NativeHealthy,
    NativeSuspect,
    WarpActive,
    WarpRecovering,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForceOverride {
    Auto,
    ForceOn,
    ForceOff,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Stay,
    SwitchToWarp(String),
    SwitchToNative(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub action: Action,
    pub next_wait: Duration,
}

#[derive(Debug, Clone)]
pub struct FailoverMachine {
    phase: Phase,
    bad: u32,
    good: u32,
    normal_interval: Duration,
    suspect_interval: Duration,
    warp_interval: Duration,
    bad_max_reachable: usize,
    good_min_reachable: usize,
    bad_rounds: u32,
    good_rounds: u32,
}

impl FailoverMachine {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        normal_interval: Duration,
        suspect_interval: Duration,
        warp_interval: Duration,
        bad_max_reachable: usize,
        good_min_reachable: usize,
        bad_rounds: u32,
        good_rounds: u32,
    ) -> Self {
        Self {
            phase: Phase::NativeHealthy,
            bad: 0,
            good: 0,
            normal_interval,
            suspect_interval,
            warp_interval,
            bad_max_reachable,
            good_min_reachable,
            bad_rounds,
            good_rounds,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn mode(&self) -> Mode {
        match self.phase {
            Phase::NativeHealthy | Phase::NativeSuspect => Mode::Native,
            Phase::WarpActive | Phase::WarpRecovering => Mode::Warp,
        }
    }

    pub fn counters(&self) -> (u32, u32) {
        (self.bad, self.good)
    }

    pub fn on_force(&mut self, override_: ForceOverride) -> Action {
        match override_ {
            ForceOverride::Auto => Action::Stay,
            ForceOverride::ForceOn => {
                self.bad = 0;
                self.good = 0;
                if self.mode() == Mode::Warp {
                    self.phase = Phase::WarpActive;
                    Action::Stay
                } else {
                    self.phase = Phase::WarpActive;
                    Action::SwitchToWarp("forced".to_string())
                }
            }
            ForceOverride::ForceOff => {
                self.bad = 0;
                self.good = 0;
                if self.mode() == Mode::Native {
                    self.phase = Phase::NativeHealthy;
                    Action::Stay
                } else {
                    self.phase = Phase::NativeHealthy;
                    Action::SwitchToNative("forced".to_string())
                }
            }
        }
    }

    pub fn on_probe(&mut self, reachable: usize, total: usize) -> Decision {
        match self.phase {
            Phase::NativeHealthy => {
                if reachable <= self.bad_max_reachable {
                    self.bad = 1;
                    if self.bad >= self.bad_rounds {
                        self.switch_warp(reachable, total)
                    } else {
                        self.phase = Phase::NativeSuspect;
                        Decision {
                            action: Action::Stay,
                            next_wait: self.suspect_interval,
                        }
                    }
                } else {
                    self.bad = 0;
                    Decision {
                        action: Action::Stay,
                        next_wait: self.normal_interval,
                    }
                }
            }
            Phase::NativeSuspect => {
                if reachable <= self.bad_max_reachable {
                    self.bad = self.bad.saturating_add(1);
                    if self.bad >= self.bad_rounds {
                        self.switch_warp(reachable, total)
                    } else {
                        Decision {
                            action: Action::Stay,
                            next_wait: self.suspect_interval,
                        }
                    }
                } else {
                    self.bad = 0;
                    self.phase = Phase::NativeHealthy;
                    Decision {
                        action: Action::Stay,
                        next_wait: self.normal_interval,
                    }
                }
            }
            Phase::WarpActive | Phase::WarpRecovering => {
                if reachable >= self.good_min_reachable {
                    self.good = self.good.saturating_add(1);
                    if self.good >= self.good_rounds {
                        self.good = 0;
                        self.bad = 0;
                        self.phase = Phase::NativeHealthy;
                        Decision {
                            action: Action::SwitchToNative(format!(
                                "native ipv4 {reachable}/{total}"
                            )),
                            next_wait: self.normal_interval,
                        }
                    } else {
                        self.phase = Phase::WarpRecovering;
                        Decision {
                            action: Action::Stay,
                            next_wait: self.warp_interval,
                        }
                    }
                } else {
                    self.good = 0;
                    self.phase = Phase::WarpActive;
                    Decision {
                        action: Action::Stay,
                        next_wait: self.warp_interval,
                    }
                }
            }
        }
    }

    fn switch_warp(&mut self, reachable: usize, total: usize) -> Decision {
        self.bad = 0;
        self.good = 0;
        self.phase = Phase::WarpActive;
        Decision {
            action: Action::SwitchToWarp(format!("native ipv4 {reachable}/{total}")),
            next_wait: self.warp_interval,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> FailoverMachine {
        FailoverMachine::new(
            Duration::from_secs(5),
            Duration::from_millis(300),
            Duration::from_secs(5),
            2,
            3,
            3,
            12,
        )
    }

    #[test]
    fn full_hysteresis_and_fast_suspect_cadence() {
        let mut machine = machine();
        let first = machine.on_probe(2, 4);
        assert_eq!(first.action, Action::Stay);
        assert_eq!(first.next_wait, Duration::from_millis(300));
        assert_eq!(machine.phase(), Phase::NativeSuspect);
        assert_eq!(machine.on_probe(2, 4).action, Action::Stay);
        let third = machine.on_probe(1, 4);
        assert!(matches!(third.action, Action::SwitchToWarp(_)));
        assert_eq!(machine.phase(), Phase::WarpActive);
        for _ in 0..11 {
            assert_eq!(machine.on_probe(3, 4).action, Action::Stay);
        }
        assert!(matches!(
            machine.on_probe(4, 4).action,
            Action::SwitchToNative(_)
        ));
        assert_eq!(machine.phase(), Phase::NativeHealthy);
    }

    #[test]
    fn single_drop_does_not_flap_and_recovery_bad_round_resets() {
        let mut machine = machine();
        assert_eq!(machine.on_probe(2, 4).action, Action::Stay);
        assert_eq!(machine.on_probe(3, 4).action, Action::Stay);
        assert_eq!(machine.phase(), Phase::NativeHealthy);
        assert_eq!(machine.counters().0, 0);

        assert!(matches!(machine.on_probe(0, 4).action, Action::Stay));
        assert!(matches!(machine.on_probe(0, 4).action, Action::Stay));
        assert!(matches!(
            machine.on_probe(0, 4).action,
            Action::SwitchToWarp(_)
        ));
        assert_eq!(machine.on_probe(4, 4).action, Action::Stay);
        assert_eq!(machine.on_probe(0, 4).action, Action::Stay);
        assert_eq!(machine.counters().1, 0);
    }

    #[test]
    fn force_transitions_reset_counters() {
        let mut machine = machine();
        machine.on_probe(0, 4);
        assert!(matches!(
            machine.on_force(ForceOverride::ForceOn),
            Action::SwitchToWarp(_)
        ));
        assert_eq!(machine.counters(), (0, 0));
        assert_eq!(machine.on_force(ForceOverride::ForceOn), Action::Stay);
        assert!(matches!(
            machine.on_force(ForceOverride::ForceOff),
            Action::SwitchToNative(_)
        ));
        assert_eq!(machine.on_force(ForceOverride::ForceOff), Action::Stay);
        assert_eq!(machine.on_force(ForceOverride::Auto), Action::Stay);
    }
}
