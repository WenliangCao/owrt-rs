//! Single-owner DHCPv6 state machine. Packets, time and entropy enter
//! through separate boundaries; the controller owns the only live lease.
use super::config::{Dhcp, Exchange, Mode};
use super::encode::{Identity, Outbound, Xid};
use super::lease::{Bindings, Timers};
use super::receive::{
    Applied, Directive, Envelope, Reconfigure, Services, Status, max_rt, unicast,
};
use super::timer::{Tick, Transaction};
use super::wire::{Deadline, Options, Time, u32be};
use std::io;
use std::net::Ipv6Addr;

/// The pinned LP64 candidate descriptor occupies 192 bytes on this ABI.
const MAX_OFFERS: usize = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Action {
    Started,
    Bound,
    Informed,
    Updated,
    Reconfigured,
    Rebound,
    Router,
    Unbound,
    Stopped,
}
impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Bound => "bound",
            Self::Informed => "informed",
            Self::Updated | Self::Reconfigured => "updated",
            Self::Rebound => "rebound",
            Self::Router => "ra-updated",
            Self::Unbound => "unbound",
            Self::Stopped => "stopped",
        }
    }
    pub fn resumes(self) -> bool {
        matches!(
            self,
            Self::Bound | Self::Informed | Self::Rebound | Self::Unbound | Self::Stopped
        )
    }
}

#[derive(Default)]
pub(crate) struct Statistics {
    pub packets: [u64; 11],
    pub discarded: u64,
    pub failures: u64,
}
impl Statistics {
    fn accepted(&mut self, code: u8) {
        if let Some(value) = self.packets.get_mut(usize::from(code).wrapping_sub(1)) {
            *value = value.saturating_add(1)
        }
    }
    pub fn discard(&mut self) {
        self.discarded = self.discarded.saturating_add(1)
    }
    pub fn transmit(&mut self, msg: Exchange, ok: bool) {
        if ok {
            self.accepted(msg.number())
        } else {
            self.failures = self.failures.saturating_add(1)
        }
    }
}

struct Server {
    duid: Vec<u8>,
    unicast: Option<Ipv6Addr>,
    reconfigure: bool,
    auth: Reconfigure,
}
impl Server {
    fn new(env: &Envelope<'_>, config: &Dhcp) -> Self {
        Self {
            duid: env.server.to_vec(),
            unicast: unicast(config, env.options),
            reconfigure: env.options.first(20).is_some(),
            auth: Reconfigure::default(),
        }
    }
    fn update(&mut self, options: Options<'_>, config: &Dhcp) {
        if let Some(address) = unicast(config, options) {
            self.unicast = Some(address)
        }
        if options.first(20).is_some() {
            self.reconfigure = true
        }
        self.auth.install(options);
    }
}
struct Offer {
    server: Server,
    leases: Bindings,
    score: i16,
    sol: Option<u32>,
    inf: Option<u32>,
}
#[derive(Default)]
struct Candidates(Vec<Offer>);
impl Candidates {
    fn insert(&mut self, candidate: Offer) {
        self.0.retain(|c| c.server.duid != candidate.server.duid);
        let pos = self.0.partition_point(|c| c.score >= candidate.score);
        if pos < MAX_OFFERS {
            if self.0.len() == MAX_OFFERS {
                self.0.pop();
            }
            self.0.insert(pos, candidate);
        }
    }
}

struct Active {
    server: Server,
    leases: Bindings,
    timers: Timers,
}
enum Maintenance {
    Waiting,
    Renew(Transaction),
    Rebind(Transaction),
    Request(Transaction),
    Reconfigure(Directive, Transaction),
}
impl Maintenance {
    fn transaction(&self) -> Option<(Exchange, Transaction)> {
        match self {
            Self::Waiting => None,
            Self::Renew(t) => Some((Exchange::Renew, *t)),
            Self::Rebind(t) => Some((Exchange::Rebind, *t)),
            Self::Request(t) => Some((Exchange::Request, *t)),
            Self::Reconfigure(command, t) => Some((command.exchange(), *t)),
        }
    }
}
enum Phase {
    Solicit {
        tx: Transaction,
        offers: Candidates,
    },
    Request {
        tx: Transaction,
        selected: Offer,
        alternates: Candidates,
    },
    Info(Transaction),
    Informed {
        refresh: Deadline,
        tx: Option<Transaction>,
    },
    Bound {
        active: Active,
        work: Maintenance,
    },
    /// A Reply explicitly revoked the last usable bindings. Expose its
    /// tombstones to a single update, but keep no server, key or timers.
    /// No message can renew or release these withdrawn resources.
    Withdrawn(Bindings),
    Stopped,
}
impl Phase {
    fn discover(config: &Dhcp, now: Time) -> Self {
        let tx = Transaction::new(now);
        if config.na == Mode::None && config.pd == Mode::None {
            Self::Info(tx)
        } else {
            Self::Solicit {
                tx,
                offers: Candidates::default(),
            }
        }
    }
    fn outbound(&self) -> Option<(Exchange, Transaction)> {
        match self {
            Self::Solicit { tx, .. } => Some((Exchange::Solicit, *tx)),
            Self::Request { tx, .. } => Some((Exchange::Request, *tx)),
            Self::Info(tx) | Self::Informed { tx: Some(tx), .. } => Some((Exchange::Info, *tx)),
            Self::Bound { work, .. } => work.transaction(),
            _ => None,
        }
    }
    fn server(&self) -> Option<&Server> {
        match self {
            Self::Request { selected, .. } => Some(&selected.server),
            Self::Bound { active, .. } => Some(&active.server),
            _ => None,
        }
    }
    fn leases(&self) -> Option<&Bindings> {
        match self {
            Self::Request { selected, .. } => Some(&selected.leases),
            Self::Bound { active, .. } => Some(&active.leases),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Transmission {
    pub kind: Exchange,
    pub destination: Option<Ipv6Addr>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Idle,
    Send(Transmission),
    Notify(Action),
}

pub(crate) struct Client {
    pub identity: Identity,
    pub config: Dhcp,
    phase: Phase,
    pub services: Services,
    pub source: Option<Ipv6Addr>,
    pub stats: Statistics,
}

fn adjust_timeouts(config: &mut Dhcp, sol: Option<u32>, inf: Option<u32>) {
    if let Some(n) = sol {
        config.retry[Exchange::Solicit as usize].maximum = n
    }
    if let Some(n) = inf {
        config.retry[Exchange::Info as usize].maximum = n
    }
}
fn offer_valid(cfg: &Dhcp, leases: &Bindings) -> bool {
    !(cfg.stateful_only && leases.count() == 0
        || cfg.na == Mode::Force && leases.addresses.is_empty()
        || cfg.pd == Mode::Force && leases.delegated.is_empty())
}
fn server_score(cfg: &Dhcp, leases: &Bindings, preference: u8) -> i16 {
    let mut score = i16::from(preference);
    if cfg.na != Mode::None && leases.addresses.is_empty() {
        score -= 1000
    }
    if cfg.pd != Mode::None {
        score += leases
            .delegated
            .last()
            .map_or(-2000, |p| 2128 - i16::from(p.value.network.len()));
    }
    score
}

impl Client {
    pub fn new(now: Time, config: Dhcp, identity: Identity) -> Self {
        Self {
            phase: Phase::discover(&config, now),
            config,
            identity,
            services: Services::default(),
            source: None,
            stats: Statistics::default(),
        }
    }
    pub fn reset(&mut self, now: Time, config: Dhcp, identity: Identity) {
        let stats = std::mem::take(&mut self.stats);
        *self = Self::new(now, config, identity);
        self.stats = stats;
    }
    pub fn is_bound(&self) -> bool {
        matches!(self.phase, Phase::Bound { .. } | Phase::Informed { .. })
    }
    pub fn leases(&self) -> Option<&Bindings> {
        static EMPTY: Bindings = Bindings {
            addresses: Vec::new(),
            delegated: Vec::new(),
        };
        match &self.phase {
            Phase::Informed { .. } => Some(&EMPTY),
            Phase::Withdrawn(last) => Some(last),
            Phase::Bound { active, .. } => Some(&active.leases),
            _ => None,
        }
    }
    /// Keep subscriber events aligned with the upstream dispatch point.
    /// Passive get_state calls report the current stable processing stage.
    pub fn event_label(&self, action: Action) -> &'static str {
        match action {
            Action::Started => "INIT",
            Action::Bound | Action::Informed | Action::Reconfigured => "BOUND",
            Action::Updated if matches!(self.phase, Phase::Withdrawn(_)) => "RENEW_REPLY",
            Action::Updated
                if matches!(
                    self.phase,
                    Phase::Bound {
                        work: Maintenance::Waiting,
                        ..
                    }
                ) =>
            {
                "RENEW_REPLY"
            }
            Action::Rebound => "REBIND_REPLY",
            // The upstream string table omits DHCPV6_RESET; the "unbound"
            // subscriber event observes its catch-all, not a "RESET" label.
            Action::Unbound if !matches!(self.phase, Phase::Stopped) => "INVALID_STATE",
            Action::Unbound | Action::Stopped => "EXIT",
            Action::Updated | Action::Router => self.label(),
        }
    }
    pub fn label(&self) -> &'static str {
        if let Phase::Bound {
            work: Maintenance::Reconfigure(_, tx),
            ..
        } = &self.phase
        {
            return if tx.count() == 0 {
                "RECONF"
            } else {
                "RECONF_PROCESSING"
            };
        }
        if let Some((kind, tx)) = self.phase.outbound() {
            return match (kind, tx.count() > 0) {
                (Exchange::Solicit, false) => "SOLICIT",
                (Exchange::Solicit, true) => "SOLICIT_PROCESSING",
                (Exchange::Request, false) => "REQUEST",
                (Exchange::Request, true) => "REQUEST_PROCESSING",
                (Exchange::Renew, false) => "RENEW",
                (Exchange::Renew, true) => "RENEW_PROCESSING",
                (Exchange::Rebind, false) => "REBIND",
                (Exchange::Rebind, true) => "REBIND_PROCESSING",
                (Exchange::Info, false) => "INFO",
                (Exchange::Info, true) if matches!(self.phase, Phase::Info(_)) => {
                    "REQUEST_PROCESSING"
                }
                (Exchange::Info, true) => "INFO_PROCESSING",
                (Exchange::Release | Exchange::Decline, _) => "EXIT",
            };
        }
        if self.is_bound() || matches!(self.phase, Phase::Withdrawn(_)) {
            "BOUND_PROCESSING"
        } else {
            "EXIT"
        }
    }
    pub fn next(&self) -> Time {
        match &self.phase {
            Phase::Informed { refresh, tx: None } => refresh.at(),
            Phase::Withdrawn(_) => Time(0),
            Phase::Bound { active, work } => {
                let t = active.timers;
                let end = t.expire.at();
                match work {
                    Maintenance::Waiting => t.t1.at().min(end),
                    Maintenance::Renew(tx) | Maintenance::Reconfigure(Directive::Renew, tx) => {
                        tx.next.min(t.t2.at()).min(end)
                    }
                    Maintenance::Reconfigure(Directive::Information, tx) => {
                        tx.next.min(t.t1.at()).min(end)
                    }
                    Maintenance::Request(tx)
                    | Maintenance::Rebind(tx)
                    | Maintenance::Reconfigure(Directive::Rebind, tx) => tx.next.min(end),
                }
            }
            _ => self
                .phase
                .outbound()
                .map_or(Time(u64::MAX), |(_, t)| t.next),
        }
    }
    pub fn renew(&mut self, now: Time) {
        match &mut self.phase {
            Phase::Bound { work, .. } if !matches!(work, Maintenance::Renew(_)) => {
                *work = Maintenance::Renew(Transaction::new(now))
            }
            Phase::Informed { tx, .. } if tx.is_none() => *tx = Some(Transaction::new(now)),
            _ => (),
        }
    }
    fn promote(&mut self, now: Time) {
        let (Phase::Solicit { offers, .. }
        | Phase::Request {
            alternates: offers, ..
        }) = &mut self.phase
        else {
            return;
        };
        if offers.0.is_empty() {
            self.phase = Phase::discover(&self.config, now);
            return;
        }
        let best = offers.0.remove(0);
        let d = &mut self.config;
        adjust_timeouts(d, best.sol, best.inf);
        let no_na = best.leases.addresses.is_empty();
        let no_pd = best.leases.delegated.is_empty();
        // Keep the upstream ISP workaround unless --strict-rfc7550
        // explicitly requests missing IA types in the Request.
        let mut retry = false;
        if !d.strict_7550 || (no_na && no_pd) {
            if no_na && d.na == Mode::Try {
                d.na = Mode::None;
                retry = true
            }
            if no_pd && d.pd == Mode::Try {
                d.pd = Mode::None;
                retry = true
            }
        }
        if !retry {
            self.phase = Phase::Request {
                tx: Transaction::new(now),
                selected: best,
                alternates: std::mem::take(offers),
            };
            return;
        }
        match &mut self.phase {
            // Like upstream, repeat the Solicit at once in the same
            // transaction. A new one would draw another initial delay and
            // wait out a second collection window on every connect.
            Phase::Solicit { tx, offers } if d.na != Mode::None || d.pd != Mode::None => {
                *offers = Candidates::default();
                tx.repeat(now);
            }
            phase => *phase = Phase::discover(d, now),
        }
    }
    fn packet(
        &self,
        msg: Exchange,
        xid: Xid,
        started: Time,
        now: Time,
        buf: &mut Vec<u8>,
    ) -> Transmission {
        let server = self.phase.server();
        let empty = Bindings::default();
        Outbound {
            msg,
            xid,
            start: started,
            client: &self.identity,
            server: server.map(|s| s.duid.as_slice()),
            config: &self.config,
            bindings: self.phase.leases().unwrap_or(&empty),
        }
        .encode(now, buf);
        let destination = match msg {
            Exchange::Request | Exchange::Renew | Exchange::Release | Exchange::Decline => {
                server.and_then(|s| s.unicast)
            }
            _ => None,
        };
        Transmission {
            kind: msg,
            destination,
        }
    }
    /// Serialize release before invalidating the lease. A stopped client
    /// cannot emit a second Release when signalled twice.
    pub fn stop(
        &mut self,
        now: Time,
        release: bool,
        id: Xid,
        buf: &mut Vec<u8>,
    ) -> Option<Transmission> {
        if let Phase::Bound { active, .. } = &mut self.phase {
            active.leases.expire(now);
        }
        let send = release
            && matches!(&self.phase, Phase::Bound { active, work }
                if active.leases.count() > 0
                    && !matches!(work, Maintenance::Rebind(_)
                        | Maintenance::Reconfigure(Directive::Rebind, _)));
        let outgoing = send.then(|| self.packet(Exchange::Release, id, now, now, buf));
        self.phase = Phase::Stopped;
        outgoing
    }
    /// Advance at most one transmission per turn. Expiry always wins over
    /// retry, and waking late never grants extra time to an expired binding.
    pub fn drive(
        &mut self,
        now: Time,
        random: &mut impl FnMut() -> io::Result<[u8; 8]>,
        buf: &mut Vec<u8>,
    ) -> io::Result<Step> {
        if self.next() > now {
            return Ok(Step::Idle);
        }
        match &mut self.phase {
            Phase::Withdrawn(_) => {
                self.phase = Phase::discover(&self.config, now);
                self.source = None;
                self.services = Services::default();
            }
            Phase::Solicit { offers, .. } if !offers.0.is_empty() => self.promote(now),
            Phase::Bound { active, work } => {
                let t = active.timers;
                if t.expire.at() <= now {
                    self.phase = Phase::discover(&self.config, now);
                    self.source = None;
                    return Ok(Step::Notify(Action::Unbound));
                }
                // A pending Information-request must never mask lease timers.
                if matches!(work, Maintenance::Reconfigure(Directive::Information, _))
                    && now >= t.t1.at()
                {
                    *work = Maintenance::Waiting;
                }
                if t.t2.at() <= now
                    && matches!(
                        work,
                        Maintenance::Renew(_)
                            | Maintenance::Reconfigure(Directive::Renew, _)
                            | Maintenance::Waiting
                    )
                {
                    *work = Maintenance::Rebind(Transaction::new(now));
                    self.source = None;
                } else if matches!(work, Maintenance::Waiting) {
                    *work = Maintenance::Renew(Transaction::new(now));
                }
                // Retain zero-valid prefixes for the preceding publication
                // only. They are no longer renewable (RFC 9915 §18.2.10.1).
                active.leases.expire(now);
            }
            Phase::Informed { tx, .. } if tx.is_none() => *tx = Some(Transaction::new(now)),
            _ => (),
        }
        let (msg, tx) = match &mut self.phase {
            Phase::Solicit { tx, .. } => (Exchange::Solicit, tx),
            Phase::Request { tx, .. } => (Exchange::Request, tx),
            Phase::Info(tx) | Phase::Informed { tx: Some(tx), .. } => (Exchange::Info, tx),
            Phase::Bound { work, .. } => match work {
                Maintenance::Renew(tx) => (Exchange::Renew, tx),
                Maintenance::Rebind(tx) => (Exchange::Rebind, tx),
                Maintenance::Request(tx) => (Exchange::Request, tx),
                Maintenance::Reconfigure(d, tx) => (d.exchange(), tx),
                Maintenance::Waiting => return Ok(Step::Idle),
            },
            _ => return Ok(Step::Idle),
        };
        match tx.tick(now, msg, &self.config, random)? {
            Tick::Later => Ok(Step::Idle),
            Tick::Send(xid, start) => Ok(Step::Send(self.packet(msg, xid, start, now, buf))),
            Tick::Timeout => {
                match &mut self.phase {
                    Phase::Request { .. } => self.promote(now),
                    Phase::Bound { work, .. }
                        if !matches!(
                            work,
                            Maintenance::Rebind(_) | Maintenance::Reconfigure(Directive::Rebind, _)
                        ) =>
                    {
                        *work = Maintenance::Rebind(Transaction::new(now));
                        self.source = None;
                    }
                    _ => {
                        let was_bound = self.is_bound();
                        self.phase = Phase::discover(&self.config, now);
                        self.source = None;
                        if was_bound {
                            return Ok(Step::Notify(Action::Unbound));
                        }
                    }
                }
                Ok(Step::Idle)
            }
        }
    }
    pub fn receive(
        &mut self,
        now: Time,
        source: Ipv6Addr,
        destination: Ipv6Addr,
        raw: &[u8],
    ) -> Option<Action> {
        // An fd may become readable at the same instant as final expiry.
        if matches!(&self.phase,Phase::Bound{active,..} if active.timers.expire.at()<=now) {
            self.stats.discard();
            return None;
        }
        let exchange = if let Some((msg, tx)) = self.phase.outbound() {
            let Some(xid) = tx.xid() else {
                self.stats.discard();
                return None;
            };
            Some((msg, xid))
        } else {
            None
        };
        let server = match exchange {
            Some((Exchange::Rebind, _)) => None,
            _ => self.phase.server().map(|s| s.duid.as_slice()),
        };
        let Some(env) = Envelope::read(raw, &self.identity, server, exchange) else {
            self.stats.discard();
            return None;
        };
        if exchange.is_none() {
            if let Phase::Bound { active, work } = &mut self.phase
                && active.server.reconfigure
                && let Some(kind) = active.server.auth.accept(&env, &self.config, destination)
            {
                self.stats.accepted(10);
                if kind == Directive::Rebind {
                    self.source = None;
                }
                *work = Maintenance::Reconfigure(kind, Transaction::new(now));
            } else {
                self.stats.discard()
            }
            return None;
        }
        let (kind, _) = exchange?;
        self.stats.accepted(raw[0]);
        let opts = env.options;
        let sol = max_rt(opts, 82);
        let inf = max_rt(opts, 83);
        if let Phase::Solicit { offers, tx } = &mut self.phase {
            let applied = Applied::read(
                kind,
                &self.config,
                &self.identity,
                Bindings::default(),
                now,
                opts,
            );
            let leases = applied.bindings;
            if !offer_valid(&self.config, &leases) {
                adjust_timeouts(&mut self.config, sol, inf);
                return None;
            }
            let preference = opts
                .first(7)
                .and_then(|b| b.first().copied())
                .unwrap_or_default();
            let score = server_score(&self.config, &leases, preference);
            offers.insert(Offer {
                server: Server::new(&env, &self.config),
                score,
                leases,
                sol,
                inf,
            });
            if tx.count() > 1 || (preference == 255 && score > 0) {
                self.promote(now)
            }
            return None;
        }
        let original = match &self.phase {
            Phase::Bound { active, .. } => active.leases.clone(),
            _ => Bindings::default(),
        };
        let Applied {
            bindings,
            status,
            updated,
        } = Applied::read(kind, &self.config, &self.identity, original, now, opts);
        match status {
            Status::Retry => return None,
            Status::Multicast => {
                if let Phase::Request { selected, .. } = &mut self.phase {
                    selected.server.unicast = None
                }
                if let Phase::Bound { active, .. } = &mut self.phase {
                    active.server.unicast = None
                }
                return None;
            }
            Status::Request => {
                if let Phase::Bound { active, work } = &mut self.phase {
                    if kind == Exchange::Rebind {
                        active.server = Server::new(&env, &self.config)
                    }
                    *work = Maintenance::Request(Transaction::new(now))
                }
                return None;
            }
            Status::Success => (),
        }
        adjust_timeouts(&mut self.config, sol, inf);
        if kind == Exchange::Info {
            let ttl = opts
                .first(32)
                .filter(|b| b.len() == 4)
                .and_then(|b| u32be(b, 0))
                .unwrap_or(self.config.irt_default)
                .max(self.config.irt_min);
            self.services = Services::parse(opts);
            self.source = Some(source);
            if let Phase::Bound { work, .. } = &mut self.phase {
                *work = Maintenance::Waiting;
                return Some(Action::Reconfigured);
            }
            let initial = !self.is_bound();
            self.phase = Phase::Informed {
                refresh: Deadline::after(now, ttl),
                tx: None,
            };
            return initial.then_some(Action::Informed);
        }
        let Some(mut timers) = bindings.timers(now) else {
            if self.is_bound() && updated != 0 {
                // A zero-valid Reply is not a local expiry. The last PD
                // still has to reach netifd (including class/exclusion)
                // before rediscovery, even if there is no address left.
                self.services = Services::parse(opts);
                self.source = Some(source);
                self.phase = Phase::Withdrawn(bindings);
                return Some(if kind == Exchange::Rebind {
                    Action::Rebound
                } else {
                    Action::Updated
                });
            }
            return None;
        };
        if kind == Exchange::Rebind && !offer_valid(&self.config, &bindings) {
            return None;
        }
        let partial = updated != bindings.count()
            && timers.t1.at() <= now
            && (kind == Exchange::Renew || kind == Exchange::Rebind && timers.t2.at() <= now);
        if partial && updated == 0 {
            return None;
        }
        // A deprecated but still valid address can have zero derived T1/T2.
        // Never start repeated transactions within the same clock tick.
        if timers.t1.at() <= now && !partial {
            timers.t1 = Deadline::after(now, 1);
        }
        self.services = Services::parse(opts);
        if let Phase::Bound { active, work } = &mut self.phase {
            if matches!(kind, Exchange::Rebind | Exchange::Request) {
                self.source = Some(source);
                if env.server != active.server.duid {
                    active.server = Server::new(&env, &self.config)
                }
            }
            active.server.update(opts, &self.config);
            active.leases = bindings;
            active.timers = timers;
            let action = match (&work, partial, kind) {
                (Maintenance::Reconfigure(..), false, _) => Action::Reconfigured,
                (_, false, Exchange::Rebind) => Action::Rebound,
                _ => Action::Updated,
            };
            if !partial {
                *work = Maintenance::Waiting;
            }
            return Some(action);
        }
        let Phase::Request { selected, .. } = std::mem::replace(&mut self.phase, Phase::Stopped)
        else {
            return None;
        };
        let mut server = selected.server;
        server.update(opts, &self.config);
        self.source = Some(source);
        self.phase = Phase::Bound {
            active: Active {
                server,
                leases: bindings,
                timers,
            },
            work: Maintenance::Waiting,
        };
        Some(Action::Bound)
    }
}

#[cfg(test)]
#[path = "oracle.rs"]
mod oracle;
