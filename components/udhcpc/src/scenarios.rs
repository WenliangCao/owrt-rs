//! Inject only synthetic effects at the Host boundary. The code deciding
//! how long to wait, what to send or when to withdraw is always production.
use super::cli::Config;
use super::client::{self, Host, Listen, Time, Wake};
use super::fixtures::*;
use super::hook::Hook;
use super::wire::{Frame, Link, PREFIX, RX_MAX, Target, Xid};
use std::collections::VecDeque;
use std::fmt;
use std::io;

#[derive(Clone)]
enum Step {
    Tick,
    After(u64, Vec<u8>),
    Old,
    Renew,
    Release,
    Stop,
    Interrupted(u64),
    Noise(u64),
    BadRead,
    Reindex,
    NewMac,
    Gone,
    StopAfterReplacement,
    RenewOnReplacement { changed_mac: bool },
    FailPoll,
}
use Step::*;

struct Sent {
    at: u64,
    link: Link,
    frame: Frame,
}
impl Sent {
    fn body(&self) -> &[u8] {
        match self.frame.target {
            Target::Broadcast => &self.frame.bytes()[PREFIX..],
            Target::Unicast(..) => self.frame.bytes(),
        }
    }
    fn kind(&self) -> u8 {
        self.body()[242]
    }
    fn server(&self) -> Option<[u8; 4]> {
        match self.frame.target {
            Target::Broadcast => None,
            Target::Unicast(_, s) => Some(s.0.octets()),
        }
    }
    fn xid(&self) -> &[u8] {
        &self.body()[4..8]
    }
}

struct Scenario {
    steps: VecDeque<Step>,
    link: Option<Link>,
    socket: Listen,
    time: u64,
    id: u32,
    sent: Vec<Sent>,
    hooks: Vec<(u64, &'static str)>,
    waits: Vec<Option<u64>>,
    installed: Option<[u8; 4]>,
    release_pending: bool,
    detached: u8,
    fail_detach: bool,
    fail_renew: bool,
    fail_entropy: bool,
    fail_send: bool,
    hold: u64,
}
impl Scenario {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            steps: steps.into(),
            link: Some(LINK),
            socket: Listen::None,
            time: 0,
            id: 0,
            sent: Vec::new(),
            hooks: Vec::new(),
            waits: Vec::new(),
            installed: None,
            release_pending: false,
            detached: 0,
            fail_detach: false,
            fail_renew: false,
            fail_entropy: false,
            fail_send: false,
            hold: 0,
        }
    }
    fn run(&mut self, options: &[&str]) -> io::Result<u8> {
        let cfg = Config::parse(
            ["-i", "eth0.7"]
                .into_iter()
                .chain(options.iter().copied())
                .map(Into::into),
        )
        .unwrap();
        let outcome = client::drive(cfg, self, LINK);
        assert!(
            self.steps.is_empty(),
            "{} steps not reached",
            self.steps.len()
        );
        outcome
    }
    fn foreground(&mut self) {
        assert_eq!(self.run(&["-f", "-t0"]).unwrap(), 0);
    }
    fn events(&self) -> Vec<&'static str> {
        self.hooks.iter().map(|&(_, name)| name).collect()
    }
    fn inject(&self, mut packet: Vec<u8>, id: u32, out: &mut [u8; RX_MAX]) -> Wake {
        packet[4..8].copy_from_slice(&id.to_le_bytes());
        packet[28..34].copy_from_slice(&self.link.unwrap().mac);
        out[..packet.len()].copy_from_slice(&packet);
        Wake::Datagram(packet.len())
    }
}

impl Host for Scenario {
    fn now(&self) -> Time {
        Time(self.time)
    }
    fn link(&self) -> io::Result<Link> {
        self.link.ok_or(io::ErrorKind::NotFound.into())
    }
    fn xid(&mut self) -> io::Result<Xid> {
        if self.fail_entropy && self.id > 0 {
            return Err(io::ErrorKind::Other.into());
        }
        self.id += 1;
        Ok(Xid(self.id.to_le_bytes()))
    }
    fn listen(&mut self, how: Listen, link: Link) -> io::Result<()> {
        assert!(how == Listen::None || Some(link) == self.link);
        if how == Listen::Udp && self.fail_renew {
            return Err(io::ErrorKind::AddrNotAvailable.into());
        }
        self.socket = how;
        Ok(())
    }
    fn send(&mut self, frame: &Frame, link: Link) -> io::Result<()> {
        assert!(Some(link) == self.link);
        let sent = Sent {
            frame: frame.clone(),
            link,
            at: self.time,
        };
        // Independent monitor: the only authority for a client address is
        // the most recent unwithdrawn bound/renew callback.
        if sent.body()[12..16] != [0; 4] {
            assert_eq!(
                sent.body()[12..16],
                self.installed.expect("no assigned address")
            );
        } else {
            assert!(self.installed.is_none());
        }
        assert!(!self.release_pending);
        self.release_pending = sent.kind() == 7;
        assert_eq!(&sent.body()[28..34], &link.mac);
        assert!(
            match (sent.kind(), sent.server()) {
                (7, _) => self.socket == Listen::None,
                (3, Some(_)) => self.socket == Listen::Udp,
                (1 | 3, None) => self.socket == Listen::Packet,
                _ => false,
            },
            "receiver must be open before sending"
        );
        let failed = sent.kind() == 3
            && sent.body()[12..16] != [0; 4]
            && std::mem::take(&mut self.fail_send);
        self.sent.push(sent);
        if failed {
            Err(io::ErrorKind::NetworkUnreachable.into())
        } else {
            Ok(())
        }
    }
    fn wait(&mut self, millis: Option<u64>, out: &mut [u8; RX_MAX]) -> io::Result<Wake> {
        self.waits.push(millis);
        let step = self.steps.pop_front().unwrap_or(Stop);
        match step {
            Tick if millis.is_none() => Ok(Wake::Ignored),
            Tick => {
                self.time += millis.unwrap();
                Ok(Wake::Timeout)
            }
            After(delay, packet) => {
                self.time += delay;
                Ok(self.inject(packet, self.id, out))
            }
            Old => Ok(self.inject(reply(5, WAN, Some(SERVER), Some(60)), self.id - 1, out)),
            Renew => Ok(Wake::Renew),
            Release => Ok(Wake::Release),
            Stop => Ok(Wake::Stop),
            Interrupted(elapsed) => {
                self.time += elapsed;
                Err(io::ErrorKind::Interrupted.into())
            }
            Noise(elapsed) => {
                self.time += elapsed;
                Ok(Wake::Ignored)
            }
            BadRead => Ok(Wake::ReadError(io::ErrorKind::BrokenPipe.into())),
            Reindex | NewMac => {
                let mut next = LINK;
                next.index += 1;
                if matches!(step, NewMac) {
                    next.mac[5] += 1;
                }
                let pending = self.inject(reply(5, WAN, Some(SERVER), Some(60)), self.id, out);
                self.link = Some(next);
                Ok(pending)
            }
            Gone => {
                self.link = None;
                Ok(Wake::Timeout)
            }
            RenewOnReplacement { changed_mac } => {
                let mut next = Link { index: 9, ..LINK };
                if changed_mac {
                    next.mac[5] += 1;
                }
                self.link = Some(next);
                Ok(Wake::Renew)
            }
            StopAfterReplacement => {
                self.link = Some(Link { index: 9, ..LINK });
                Ok(Wake::Stop)
            }
            FailPoll => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
    fn run(&mut self, hook: Hook<'_>) {
        match hook {
            Hook::Bound(p) => assert!(self.installed.replace(p.yiaddr.octets()).is_none()),
            Hook::Renew(p) => assert!(self.installed.replace(p.yiaddr.octets()).is_some()),
            Hook::Deconfig => {
                self.installed = None;
                self.release_pending = false;
            }
            Hook::LeaseFail => assert!(self.installed.is_none()),
            Hook::Nak(_) => (),
        }
        self.hooks.push((self.time, hook.name()));
        if matches!(hook, Hook::Bound(_) | Hook::Renew(_)) {
            self.time += self.hold;
        }
    }
    fn detach(&mut self) -> io::Result<()> {
        self.detached += 1;
        if self.fail_detach {
            Err(io::ErrorKind::PermissionDenied.into())
        } else {
            Ok(())
        }
    }
    fn log(&self, _: bool, _: fmt::Arguments<'_>) {}
}

fn offer() -> Step {
    After(0, reply(2, WAN, Some(SERVER), None))
}
fn ack(seconds: u32) -> Step {
    After(0, reply(5, WAN, Some(SERVER), Some(seconds)))
}

#[test]
fn repeated_60_second_lease_callbacks_survive_duplicates_stale_ids_and_changed_ip() {
    let mut steps = vec![offer(), ack(60)];
    for _ in 0..120 {
        steps.extend([Tick, Old, ack(60)]);
    }
    let next = [192, 0, 2, 101];
    steps.extend([Tick, After(0, reply(5, next, Some(SERVER), Some(60))), Stop]);
    let mut s = Scenario::new(steps);
    assert_eq!(s.run(&["-f", "-R", "-t0"]).unwrap(), 0);
    assert_eq!(s.hooks[0], (0, "deconfig"));
    assert_eq!(s.hooks[1], (0, "bound"));
    for i in 1..=121 {
        assert_eq!(s.hooks[i + 1], (i as u64 * 30_000, "renew"));
        assert_ne!(s.sent[i].xid(), s.sent[i + 1].xid());
        assert_eq!(s.sent[i + 1].server(), Some(SERVER));
    }
    assert_eq!(s.hooks.len(), 124);
    assert_eq!(s.hooks.last(), Some(&(3_630_000, "deconfig")));
    let last = s.sent.last().unwrap();
    assert_eq!(last.kind(), 7);
    assert_eq!(&last.body()[12..16], &next);
}

#[test]
fn short_leases_and_callback_cost_never_extend_expiration() {
    for secs in [1u32, 2, 3, 7, 29, 30, 31, 59, 60, 61] {
        let duration = u64::from(secs) * 1000;
        for hold in [0, duration / 2, duration - 1, duration, duration + 1] {
            let mut s = Scenario::new(vec![offer(), ack(secs), Tick, Tick]);
            s.hold = hold;
            s.run(&["-f", "-T600"]).unwrap();
            let withdrawal = s.hooks[2];
            assert_eq!(withdrawal, (duration.max(hold), "deconfig"));
            for f in &s.sent[2..] {
                if f.kind() == 3 {
                    assert!(f.at < duration);
                }
            }
        }
    }
}

#[test]
fn expired_datagrams_can_neither_install_nor_resurrect_a_lease() {
    let late = After(1100, reply(5, WAN, Some(SERVER), Some(1)));
    let mut s = Scenario::new(vec![
        offer(),
        late,
        Tick,
        ack(6),
        Tick,
        After(2000, reply(5, WAN, Some(SERVER), Some(60))),
    ]);
    s.run(&["-f", "-T3"]).unwrap();
    assert_eq!(s.events(), ["deconfig", "bound", "deconfig"]);
    assert_eq!(s.hooks[2].0, 6000);
    assert_eq!(s.sent.last().unwrap().kind(), 1);
}

#[test]
fn loss_rebinds_then_reacquires_with_previous_hint_after_three_broadcasts() {
    let mut s = Scenario::new(vec![
        offer(),
        ack(60),
        Tick,
        Tick,
        Tick,
        Tick,
        Tick,
        offer(),
        ack(60),
    ]);
    s.foreground();
    assert_eq!(s.events(), ["deconfig", "bound", "deconfig", "bound"]);
    let timeline = s
        .sent
        .iter()
        .map(|f| (f.at, f.kind(), f.server()))
        .collect::<Vec<_>>();
    assert_eq!(
        timeline,
        [
            (0, 1, None),
            (0, 3, None),
            (30_000, 3, Some(SERVER)),
            (33_000, 3, None),
            (36_000, 3, None),
            (39_000, 3, None),
            (42_000, 1, None),
            (42_000, 3, None)
        ]
    );
    assert_eq!(&s.sent[6].body()[243..249], &[50, 4, 192, 0, 2, 100]);
}

#[test]
fn owner_can_only_change_on_rebind_and_late_nak_is_ignored() {
    let new = [198, 51, 100, 1];
    let wrong = After(0, reply(5, WAN, Some(new), Some(60)));
    let nak = After(0, reply(6, [0; 4], Some(SERVER), None));
    let mut s = Scenario::new(vec![
        offer(),
        wrong.clone(),
        ack(60),
        Tick,
        wrong.clone(),
        Tick,
        wrong,
        Tick,
        nak,
        ack_from(new),
        Release,
    ]);
    s.foreground();
    assert_eq!(
        s.events(),
        ["deconfig", "bound", "renew", "renew", "deconfig"]
    );
    assert_eq!(s.sent[2].server(), Some(SERVER));
    assert_eq!(s.sent[3].server(), None);
    assert_eq!(s.sent[4].server(), Some(new));
    assert_eq!(s.sent.last().unwrap().server(), Some(new));
}

fn ack_from(server: [u8; 4]) -> Step {
    After(0, reply(5, WAN, Some(server), Some(60)))
}

#[test]
fn interruptions_and_noise_do_not_reset_the_retry_or_lease_timer() {
    let mut s = Scenario::new(vec![
        Interrupted(700),
        Noise(1300),
        offer(),
        ack(60),
        Interrupted(10_000),
        Tick,
        BadRead,
        Interrupted(10),
        Tick,
        ack(60),
    ]);
    s.foreground();
    assert_eq!(
        &s.waits[..8],
        &[
            Some(3000),
            Some(2300),
            Some(1000),
            Some(3000),
            Some(30_000),
            Some(20_000),
            Some(3000),
            Some(3000)
        ]
    );
    assert_eq!(s.hooks[2], (35_000, "renew"));
}

#[test]
fn release_wake_and_forced_renew_have_distinct_ownership() {
    let mut s = Scenario::new(vec![
        Renew,
        offer(),
        Renew,
        ack(3600),
        Renew,
        Renew,
        offer(),
        ack(60),
        Release,
        Release,
        Renew,
    ]);
    s.foreground();
    assert_eq!(
        s.events(),
        [
            "deconfig", "bound", "deconfig", "bound", "deconfig", "deconfig"
        ]
    );
    assert_eq!(s.sent.iter().filter(|f| f.kind() == 7).count(), 1);
    assert_eq!(s.waits.iter().filter(|item| item.is_none()).count(), 2);
    assert_eq!(
        &s.sent.last().unwrap().body()[243..249],
        &[50, 4, 192, 0, 2, 100]
    );
    let mut forced = Scenario::new(vec![offer(), ack(3600), Renew, Tick]);
    forced.run(&["-f", "-T90"]).unwrap();
    assert_eq!(forced.hooks[2], (30_000, "deconfig"));
}

#[test]
fn loss_of_interface_and_replacements_do_not_cross_ownership_boundaries() {
    let mut s = Scenario::new(vec![offer(), ack(60), Gone]);
    s.foreground();
    assert_eq!(s.events(), ["deconfig", "bound", "deconfig"]);
    let mut s = Scenario::new(vec![offer(), ack(60), Tick, Reindex, Tick, ack(60)]);
    s.foreground();
    assert_eq!(s.hooks[2], (33_000, "renew"));
    assert_eq!(s.sent.last().unwrap().link.index, 8);
    let mut s = Scenario::new(vec![offer(), ack(60), Tick, NewMac, offer(), ack(60)]);
    s.foreground();
    assert_eq!(s.events(), ["deconfig", "bound", "deconfig", "bound"]);
    assert_eq!(s.sent[3].kind(), 1);
    assert!(
        s.sent[3]
            .body()
            .windows(9)
            .any(|w| w == [61, 7, 1, 2, 0, 0, 0, 0, 8])
    );
    let mut s = Scenario::new(vec![offer(), ack(60), StopAfterReplacement]);
    s.run(&["-R", "-f"]).unwrap();
    assert_eq!(s.events(), ["deconfig", "bound", "deconfig"]);
    assert_eq!(s.sent.len(), 2);
}

#[test]
fn a_link_change_invalidates_old_datagrams_not_control_signals() {
    for changed_mac in [false, true] {
        let mut s = Scenario::new(vec![
            offer(),
            ack(60),
            Release,
            RenewOnReplacement { changed_mac },
            offer(),
            ack(60),
        ]);
        s.foreground();
        assert_eq!(s.events(), ["deconfig", "bound", "deconfig", "bound"]);
        assert_eq!(s.sent[3].kind(), 1);
        assert_eq!(s.sent[3].link.index, 9);
        let hint = s.sent[3]
            .body()
            .windows(6)
            .any(|w| w == [50, 4, 192, 0, 2, 100]);
        assert_eq!(hint, !changed_mac);
    }
    let mut s = Scenario::new(vec![
        offer(),
        ack(60),
        RenewOnReplacement { changed_mac: false },
        ack(60),
    ]);
    s.foreground();
    assert_eq!(s.events(), ["deconfig", "bound", "renew"]);
    assert_eq!(s.sent[2].link.index, 9);
    assert_eq!(s.sent[2].at, 0);
}

#[test]
fn failure_injection_preserves_recovery_or_withdrawal() {
    for socket in [false, true] {
        let mut s = Scenario::new(vec![offer(), ack(60), Tick, ack(60)]);
        s.fail_renew = socket;
        s.fail_send = !socket;
        s.foreground();
        assert_eq!(s.events(), ["deconfig", "bound", "renew"]);
        assert_eq!(s.sent.last().unwrap().server(), None);
    }
    for (mode, action) in [(0, vec![]), (1, vec![FailPoll]), (2, vec![Tick])] {
        let mut steps = vec![offer(), ack(60)];
        steps.extend(action);
        let mut s = Scenario::new(steps);
        s.fail_detach = mode == 0;
        s.fail_entropy = mode == 2;
        assert!(s.run(if mode == 0 { &[] } else { &["-f"] }).is_err());
        assert_eq!(s.events(), ["deconfig", "bound", "deconfig"]);
    }
}

#[test]
fn attempts_background_and_signal_progress_are_bounded() {
    let mut s = Scenario::new(vec![Tick, Tick, Tick, offer(), ack(60), Tick, ack(60)]);
    s.run(&["-bn", "-t2", "-T1", "-A4"]).unwrap();
    assert_eq!(s.detached, 1);
    assert_eq!(s.events(), ["deconfig", "leasefail", "bound", "renew"]);
    let mut s = Scenario::new(vec![Tick, Tick, Tick]);
    assert_eq!(s.run(&["-n", "-R"]).unwrap(), 1);
    assert_eq!(s.events(), ["deconfig", "leasefail"]);
    let mut s = Scenario::new(vec![Tick, Tick, Stop]);
    s.run(&["-T0", "-t0", "-f"]).unwrap();
    assert_eq!(s.waits, [Some(1000); 3]);
}

#[test]
fn finite_ownership_monitor_all_four_step_words_after_acquisition() {
    // All 8^4 words, not just random walks. Drops use the next real
    // deadline; in Released, a quiet step is a spurious wake, not a deadline.
    // The monitors in send/run check every intermediate observable effect.
    let alphabet = [
        Tick,
        Renew,
        Release,
        offer(),
        ack(60),
        Old,
        After(0, reply(6, [0; 4], Some(SERVER), None)),
        Noise(1000),
    ];
    let mut cases = 0;
    for mut n in 0..alphabet.len().pow(4) {
        let mut steps = vec![offer(), ack(60)];
        for _ in 0..4 {
            steps.push(alphabet[n % alphabet.len()].clone());
            n /= alphabet.len();
        }
        let mut s = Scenario::new(steps);
        s.run(&["-f", "-R", "-t0"]).unwrap();
        assert_eq!(s.hooks.last().unwrap().1, "deconfig");
        assert!(s.installed.is_none() && !s.release_pending);
        assert!(
            s.sent.iter().filter(|x| x.kind() == 7).count()
                <= s.hooks.iter().filter(|h| h.1 == "bound").count()
        );
        cases += 1;
    }
    assert_eq!(cases, 4096);
}

#[test]
fn addressless_renewal_keeps_its_retry_budget_on_loss_or_send_failure() {
    for server in [None, Some([0; 4])] {
        for (seconds, ticks, fail, times) in [
            (60, 4, false, vec![30_000, 33_000, 36_000, 39_000]),
            (60, 3, true, vec![30_000, 30_000, 33_000, 36_000]),
            (3600, 3, false, vec![1_800_000, 2_701_000]),
            (3600, 2, true, vec![1_800_000, 2_700_000]),
        ] {
            let grant = After(0, reply(5, WAN, server, Some(seconds)));
            let mut steps = vec![After(0, reply(2, WAN, server, None)), grant.clone()];
            steps.extend(std::iter::repeat_n(Tick, ticks));
            steps.push(grant);
            let mut s = Scenario::new(steps);
            s.fail_send = fail;
            s.foreground();
            assert!(!s.fail_send);
            assert_eq!(s.events(), ["deconfig", "bound", "renew"]);
            let renewals = &s.sent[2..];
            assert_eq!(renewals.iter().map(|f| f.at).collect::<Vec<_>>(), times);
            assert!(
                renewals
                    .iter()
                    .all(|f| f.server().is_none() && f.kind() == 3 && f.body()[12..16] == WAN)
            );
            // A rebind continues the exchange; a later renewal is a new one.
            assert_eq!(renewals[0].xid() == renewals[1].xid(), seconds == 60);
        }
    }
}

#[test]
fn addressless_manual_renew_remains_interruptible() {
    for server in [None, Some([0; 4])] {
        let offer = After(0, reply(2, WAN, server, None));
        let grant = After(0, reply(5, WAN, server, Some(60)));
        let mut s = Scenario::new(vec![
            offer.clone(),
            grant.clone(),
            Renew,
            Renew,
            offer,
            grant,
        ]);
        s.foreground();
        assert_eq!(s.events(), ["deconfig", "bound", "deconfig", "bound"]);
        assert_eq!(
            s.sent.iter().map(Sent::kind).collect::<Vec<_>>(),
            [1, 3, 3, 1, 3]
        );
        assert!(s.sent.iter().all(|f| f.server().is_none()));
        assert_eq!(s.sent[2].body()[12..16], WAN);
        assert_ne!(s.sent[2].xid(), s.sent[3].xid());
        assert_eq!(s.sent[3].xid(), s.sent[4].xid());
    }
}

#[test]
fn addressless_and_refresh_deadline_cases() {
    for server in [None, Some([0; 4])] {
        let mut s = Scenario::new(vec![
            After(0, reply(2, WAN, server, None)),
            After(0, reply(5, WAN, server, Some(60))),
            Tick,
            After(0, reply(5, WAN, server, Some(60))),
            Release,
        ]);
        s.foreground();
        assert_eq!(s.events(), ["deconfig", "bound", "renew", "deconfig"]);
        assert!(s.sent.iter().all(|f| f.server().is_none()));
        assert_eq!(s.sent[2].at, 30_000);
    }
    for (duration, t1) in [(None, 1_800_000), (Some(u32::MAX), 1_073_741_823_000)] {
        let mut s = Scenario::new(vec![
            offer(),
            After(0, reply(5, WAN, Some(SERVER), duration)),
            Tick,
        ]);
        s.foreground();
        assert_eq!(s.sent.last().unwrap().at, t1);
    }
}

#[test]
fn stale_and_unacceptable_owner_do_not_interrupt_a_valid_exchange() {
    let mut s = Scenario::new(vec![
        offer(),
        Old,
        After(0, reply(6, [0; 4], Some([198, 51, 100, 1]), None)),
        ack(60),
        Tick,
        Old,
        ack(60),
        Tick,
        After(0, reply(6, [0; 4], Some(SERVER), None)),
        Tick,
        offer(),
        ack(60),
    ]);
    s.foreground();
    assert_eq!(
        s.events(),
        ["deconfig", "bound", "renew", "nak", "deconfig", "bound"]
    );
    assert_eq!(s.hooks.last().unwrap().0, 63_000);
}
