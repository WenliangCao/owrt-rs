//! Single owner, explicit transitions and monotonic absolute deadlines.
//! No lease is stored outside a state which is entitled to use it.
use super::cli::{Config, Failure};
use super::hook::Hook;
use super::wire::{Binding, Frame, Link, Message, Packet, RX_MAX, Reply, Server, Target, Xid};
use std::fmt;
use std::io;
use std::net::Ipv4Addr;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Time(pub u64); // CLOCK_MONOTONIC milliseconds
impl Time {
    fn after(self, seconds: u32) -> Self {
        Self(self.0.saturating_add(u64::from(seconds) * 1000))
    }
    fn until(self, other: Self) -> u64 {
        other.0.saturating_sub(self.0)
    }
    fn halfway(self, end: Self) -> Self {
        let remain = self.until(end);
        // Keep the installed client’s whole-second schedule on normal
        // leases. Do not round a genuinely short lease up to 30 seconds.
        let delay = if remain >= 2000 {
            remain.div_ceil(1000) / 2 * 1000
        } else {
            remain.div_ceil(2)
        };
        Self(self.0.saturating_add(delay))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Listen {
    None,
    Packet,
    Udp,
}

pub(super) enum Wake {
    Timeout,
    Renew,
    Release,
    Stop,
    Datagram(usize),
    Ignored,
    ReadError(io::Error),
}

/// Time, entropy and OS effects remain at the outer edge. The offline oracle
/// exercises this very loop, never a second implementation of the transition rules.
pub(super) trait Host {
    fn now(&self) -> Time;
    fn link(&self) -> io::Result<Link>;
    fn xid(&mut self) -> io::Result<Xid>;
    fn listen(&mut self, how: Listen, link: Link) -> io::Result<()>;
    fn send(&mut self, frame: &Frame, link: Link) -> io::Result<()>;
    fn wait(&mut self, millis: Option<u64>, buffer: &mut [u8; RX_MAX]) -> io::Result<Wake>;
    fn run(&mut self, hook: Hook<'_>);
    fn detach(&mut self) -> io::Result<()>;
    fn log(&self, error: bool, message: fmt::Arguments<'_>);
}

#[derive(Clone, Copy)]
struct Exchange {
    id: Xid,
    started: Time,
}

#[derive(Clone, Copy)]
struct Lease {
    binding: Binding,
    expires: Time,
}

impl Lease {
    // The destination selects the receiver, not the renewal phase.
    // Without a server ID the first request must be broadcast too, but
    // it still owns the normal timeout and long-lease backoff.
    fn renewal_listener(self) -> Listen {
        match Message::Renew(self.binding).target() {
            Target::Broadcast => Listen::Packet,
            Target::Unicast(..) => Listen::Udp,
        }
    }
}

#[derive(Clone, Copy)]
enum State {
    // Includes the -A and NAK pauses. No reply is acceptable until Discover.
    Start {
        hint: Option<Ipv4Addr>,
        at: Time,
    },
    Discover {
        tx: Exchange,
        hint: Option<Ipv4Addr>,
        sent: u32,
        at: Time,
    },
    Request {
        tx: Exchange,
        offer: Binding,
        asked: Time,
        sent: u8,
        at: Time,
    },
    Bound {
        lease: Lease,
        at: Time,
    },
    Renew {
        tx: Exchange,
        lease: Lease,
        manual: bool,
        at: Time,
    },
    Rebind {
        tx: Exchange,
        lease: Lease,
        sent: u8,
        at: Time,
    },
    Released {
        hint: Option<Ipv4Addr>,
    },
}

impl State {
    fn lease(self) -> Option<Lease> {
        match self {
            Self::Bound { lease, .. } | Self::Renew { lease, .. } | Self::Rebind { lease, .. } => {
                Some(lease)
            }
            _ => None,
        }
    }
    fn transaction(self) -> Option<Exchange> {
        match self {
            Self::Discover { tx, .. }
            | Self::Request { tx, .. }
            | Self::Renew { tx, .. }
            | Self::Rebind { tx, .. } => Some(tx),
            _ => None,
        }
    }
    fn deadline(self) -> Option<Time> {
        match self {
            Self::Start { at, .. } | Self::Discover { at, .. } | Self::Request { at, .. } => {
                Some(at)
            }
            Self::Bound { lease, at }
            | Self::Renew { lease, at, .. }
            | Self::Rebind { lease, at, .. } => Some(at.min(lease.expires)),
            Self::Released { .. } => None,
        }
    }
    fn listener(self) -> Listen {
        match self {
            Self::Start { .. } | Self::Bound { .. } | Self::Released { .. } => Listen::None,
            Self::Discover { .. } | Self::Request { .. } | Self::Rebind { .. } => Listen::Packet,
            Self::Renew { lease, .. } => lease.renewal_listener(),
        }
    }
}

struct Client<'a, H> {
    host: &'a mut H,
    cfg: Config,
    link: Link,
    state: State,
    discovers_logged: u8,
}

pub(super) fn drive(cfg: Config, host: &mut impl Host, link: Link) -> io::Result<u8> {
    let state = State::Start {
        hint: cfg.requested,
        at: host.now(),
    };
    let mut client = Client {
        host,
        cfg,
        link,
        state,
        discovers_logged: 0,
    };
    client.cfg.set_mac(link.mac);
    client.host.log(false, format_args!("started, v1.37.0"));
    client.host.run(Hook::Deconfig);
    let result = client.run();
    // A fatal OS failure cannot leave an installed lease with no owner.
    // The supervisor can re-create the client after withdrawal.
    if result.is_err() && client.state.lease().is_some() {
        client.host.run(Hook::Deconfig);
    }
    result
}

impl<H: Host> Client<'_, H> {
    fn exchange(&mut self) -> io::Result<Exchange> {
        Ok(Exchange {
            id: self.host.xid()?,
            started: self.host.now(),
        })
    }
    fn listen(&mut self, how: Listen) -> io::Result<()> {
        self.host.listen(how, self.link)
    }
    fn send(&mut self, msg: Message, tx: Exchange) -> bool {
        let age = (tx.started.until(self.host.now()) / 1000).min(u64::from(u16::MAX)) as u16;
        let frame = Frame::new(msg, tx.id, age, self.link.mac, &self.cfg);
        if let Err(e) = self.host.send(&frame, self.link) {
            self.host.log(true, format_args!("send: {e}"));
            false
        } else {
            true
        }
    }
    fn retry(&self) -> Time {
        // A zero timeout must not starve the signal pipe in unlimited mode.
        self.host.now().after(self.cfg.interval.max(1))
    }
    fn detach(&mut self) -> io::Result<()> {
        self.host.detach()?;
        self.cfg.foreground = true;
        self.cfg.failure = Failure::Retry;
        Ok(())
    }

    fn discover(&mut self, hint: Option<Ipv4Addr>, sent: u32, tx: Exchange) -> io::Result<()> {
        self.listen(Listen::Packet)?;
        if self.discovers_logged < 3 {
            self.discovers_logged += 1;
            self.host.log(false, format_args!("broadcasting discover"));
        }
        self.send(Message::Discover(hint), tx);
        self.state = State::Discover {
            hint,
            tx,
            sent: sent.saturating_add(1),
            at: self.retry(),
        };
        Ok(())
    }

    fn select(&mut self, offer: Binding, tx: Exchange, sent: u8, asked: Time) -> io::Result<()> {
        self.listen(Listen::Packet)?;
        self.host.log(
            false,
            format_args!(
                "broadcasting select for {}, server {}",
                offer.ip.ip(),
                offer.server.0
            ),
        );
        self.send(Message::Select(offer), tx);
        self.state = State::Request {
            offer,
            tx,
            asked,
            sent: sent + 1,
            at: self.retry(),
        };
        Ok(())
    }

    fn fail(&mut self, hint: Option<Ipv4Addr>) -> io::Result<Option<u8>> {
        self.listen(Listen::None)?;
        self.host.run(Hook::LeaseFail);
        match self.cfg.failure {
            Failure::Detach => {
                self.host
                    .log(false, format_args!("no lease, forking to background"));
                self.detach()?;
            }
            Failure::Quit => {
                self.host.log(false, format_args!("no lease, failing"));
                return Ok(Some(1));
            }
            Failure::Retry => (),
        }
        self.state = State::Start {
            hint,
            at: self.host.now().after(self.cfg.pause),
        };
        Ok(None)
    }

    fn renew(&mut self, mut lease: Lease, manual: bool) -> io::Result<()> {
        let tx = self.exchange()?;
        if manual {
            lease.expires = lease.expires.min(tx.started.after(30));
        }
        // Open the interface-bound socket *before* the request so that
        // even an immediate reply from an on-link server can be received.
        let listener = lease.renewal_listener();
        if let Err(e) = self.listen(listener) {
            self.host.log(true, format_args!("renew socket: {e}"));
            return self.renew_failed(lease, tx, manual);
        }
        if listener == Listen::Packet {
            self.host.log(false, format_args!("broadcasting renew"));
        } else {
            self.host.log(
                false,
                format_args!("sending renew to server {}", lease.binding.server.0),
            );
        }
        if self.send(Message::Renew(lease.binding), tx) {
            self.state = State::Renew {
                tx,
                lease,
                manual,
                at: self.retry(),
            };
            Ok(())
        } else {
            self.renew_failed(lease, tx, manual)
        }
    }
    fn renew_failed(&mut self, lease: Lease, tx: Exchange, manual: bool) -> io::Result<()> {
        let now = self.host.now();
        if !manual && now.until(lease.expires) > 30_000 {
            self.listen(Listen::None)?;
            self.state = State::Bound {
                lease,
                at: now.halfway(lease.expires),
            };
            Ok(())
        } else {
            self.rebind(lease, tx, 0)
        }
    }
    fn rebind(&mut self, lease: Lease, tx: Exchange, sent: u8) -> io::Result<()> {
        if sent >= 3 || self.host.now() >= lease.expires {
            return self.lose(Some(lease.binding.ip.ip()));
        }
        self.listen(Listen::Packet)?;
        self.host.log(false, format_args!("broadcasting renew"));
        self.send(Message::Rebind(lease.binding.ip), tx);
        self.state = State::Rebind {
            tx,
            lease,
            sent: sent + 1,
            at: self.retry(),
        };
        Ok(())
    }

    fn lose(&mut self, hint: Option<Ipv4Addr>) -> io::Result<()> {
        self.listen(Listen::None)?;
        self.host
            .log(false, format_args!("lease lost, entering init state"));
        self.host.run(Hook::Deconfig);
        self.state = State::Start {
            hint,
            at: self.host.now(),
        };
        Ok(())
    }

    fn release(&mut self) -> io::Result<()> {
        self.listen(Listen::None)?;
        if let Some(lease) = self.state.lease().filter(|l| {
            self.host.now() < l.expires && self.host.link().is_ok_and(|link| link == self.link)
        }) {
            let b = lease.binding;
            self.host.log(
                false,
                format_args!("unicasting a release of {} to {}", b.ip.ip(), b.server.0),
            );
            match self.exchange() {
                Ok(tx) => {
                    self.host.log(false, format_args!("sending release"));
                    self.send(Message::Release(b), tx);
                }
                Err(e) => self.host.log(true, format_args!("release id: {e}")),
            }
        }
        self.host
            .log(false, format_args!("entering released state"));
        self.host.run(Hook::Deconfig);
        let hint = match self.state {
            State::Start { hint, .. } | State::Discover { hint, .. } | State::Released { hint } => {
                hint
            }
            State::Request { offer, .. } => Some(offer.ip.ip()),
            State::Bound { lease, .. }
            | State::Renew { lease, .. }
            | State::Rebind { lease, .. } => Some(lease.binding.ip.ip()),
        };
        self.state = State::Released { hint };
        Ok(())
    }

    fn quit(&mut self) -> io::Result<u8> {
        if self.cfg.release {
            self.release()?;
        }
        Ok(0)
    }

    fn tick(&mut self) -> io::Result<Option<u8>> {
        if let Some(lease) = self.state.lease()
            && self.host.now() >= lease.expires
        {
            self.lose(Some(lease.binding.ip.ip()))?;
            return Ok(None);
        }
        match self.state {
            State::Start { hint, .. } => {
                let tx = self.exchange()?;
                self.discover(hint, 0, tx)?;
            }
            State::Discover { tx, hint, sent, .. } => {
                if self.cfg.tries != 0 && sent >= self.cfg.tries {
                    return self.fail(hint);
                }
                self.discover(hint, sent, tx)?;
            }
            State::Request {
                tx,
                offer,
                asked,
                sent,
                ..
            } => {
                if sent >= 3 {
                    return self.fail(Some(offer.ip.ip()));
                }
                self.select(offer, tx, sent, asked)?;
            }
            State::Bound { lease, .. } => self.renew(lease, false)?,
            State::Renew {
                lease, tx, manual, ..
            } => self.renew_failed(lease, tx, manual)?,
            State::Rebind {
                lease, tx, sent, ..
            } => self.rebind(lease, tx, sent)?,
            State::Released { .. } => (),
        }
        Ok(None)
    }

    fn manual(&mut self) -> io::Result<()> {
        match self.state {
            State::Start { .. }
            | State::Discover { .. }
            | State::Request { .. }
            | State::Rebind { .. } => {}
            State::Bound { lease, .. }
            | State::Renew {
                lease,
                manual: false,
                ..
            } => self.renew(lease, true)?,
            State::Renew {
                lease,
                manual: true,
                ..
            } => {
                self.listen(Listen::None)?;
                self.host.run(Hook::Deconfig);
                self.state = State::Start {
                    hint: Some(lease.binding.ip.ip()),
                    at: self.host.now(),
                };
            }
            State::Released { hint } => {
                self.state = State::Start {
                    hint,
                    at: self.host.now(),
                }
            }
        }
        Ok(())
    }

    fn receive(&mut self, bytes: &[u8]) -> io::Result<Option<u8>> {
        let Some(tx) = self.state.transaction() else {
            return Ok(None);
        };
        let Some(packet) = Packet::decode(bytes, tx.id, self.link.mac) else {
            return Ok(None);
        };
        let (owner, asked, initial) = match self.state {
            State::Discover { .. } => {
                if let Reply::Offer(offer) = packet.kind {
                    if packet.server.is_none() {
                        self.host
                            .log(false, format_args!("no server ID, using 0.0.0.0"));
                    }
                    self.select(offer, tx, 0, self.host.now())?;
                }
                return Ok(None);
            }
            State::Request { offer, asked, .. } => (offer.server, asked, true),
            State::Renew { lease, .. } | State::Rebind { lease, .. } => {
                (lease.binding.server, tx.started, false)
            }
            _ => return Ok(None),
        };
        match packet.kind {
            Reply::Offer(_) => (),
            Reply::Nak => {
                if packet.server.unwrap_or(Server(Ipv4Addr::UNSPECIFIED)) != owner {
                    return Ok(None);
                }
                self.listen(Listen::None)?;
                self.host.log(false, format_args!("received DHCP NAK"));
                self.host.run(Hook::Nak(&packet));
                if !initial {
                    self.host.run(Hook::Deconfig);
                }
                self.state = State::Start {
                    hint: None,
                    at: self.host.now().after(3),
                };
            }
            Reply::Ack { ip, lease } => {
                let duration = lease.unwrap_or(3600);
                let expires = asked.after(duration.min(i32::MAX as u32));
                if self.host.now() >= expires {
                    return Ok(None);
                }
                let server = packet.server.unwrap_or(owner);
                if server != owner
                    && !owner.0.is_unspecified()
                    && !matches!(self.state, State::Rebind { .. })
                {
                    return Ok(None);
                }
                self.listen(Listen::None)?;
                self.host.log(
                    false,
                    format_args!(
                        "lease of {} obtained from {}, lease time {}{}",
                        ip.ip(),
                        server.0,
                        duration,
                        if lease.is_none() { " (default)" } else { "" }
                    ),
                );
                self.host.run(if initial {
                    Hook::Bound(&packet)
                } else {
                    Hook::Renew(&packet)
                });
                // -qR quits from REQUESTING in BusyBox: deconfigure but do
                // not transmit a RELEASE for a lease not yet in BOUND.
                if self.cfg.quit {
                    return self.quit().map(Some);
                }
                if self.cfg.failure == Failure::Quit {
                    self.cfg.failure = Failure::Retry;
                }
                self.state = State::Bound {
                    lease: Lease {
                        binding: Binding { ip, server },
                        expires,
                    },
                    at: self.host.now().halfway(expires),
                };
                if !self.cfg.foreground {
                    self.detach()?;
                }
            }
        }
        Ok(None)
    }

    fn refresh(&mut self, link: Link) -> io::Result<()> {
        if link != self.link {
            let replaced = link.mac != self.link.mac;
            self.link = link;
            self.cfg.set_mac(link.mac);
            if replaced {
                if self.state.lease().is_some() {
                    self.lose(None)?;
                } else if matches!(self.state, State::Released { .. }) {
                    self.state = State::Released { hint: None };
                } else {
                    self.listen(Listen::None)?;
                    self.state = State::Start {
                        hint: None,
                        at: self.host.now(),
                    };
                }
            } else {
                self.listen(self.state.listener())?;
            }
        }
        Ok(())
    }

    fn run(&mut self) -> io::Result<u8> {
        let mut buf = [0; RX_MAX];
        let mut reopen = None::<Time>;
        loop {
            let now = self.host.now();
            let timeout = self
                .state
                .deadline()
                .into_iter()
                .chain(reopen)
                .min()
                .map(|t| now.until(t));
            let wake = if timeout == Some(0) {
                Wake::Timeout
            } else {
                match self.host.wait(timeout, &mut buf) {
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    other => other?,
                }
            };
            let now = self.host.now();
            if matches!(wake, Wake::Stop) {
                self.host.log(false, format_args!("received SIGTERM"));
                return self.quit();
            }
            if matches!(wake, Wake::Release) {
                self.release()?;
                reopen = None;
                continue;
            }
            if matches!(wake, Wake::Ignored) {
                continue;
            }
            if let Wake::ReadError(e) = wake {
                self.host
                    .log(true, format_args!("read error: {e}, reopening socket"));
                self.listen(Listen::None)?;
                reopen = Some(now.after(self.cfg.interval.max(1)));
                continue;
            }
            let link = match self.host.link() {
                Ok(link) => link,
                Err(e) => {
                    self.host.log(true, format_args!("interface lost: {e}"));
                    // Do not unicast using a stale interface index.
                    if self.cfg.release || self.state.lease().is_some() {
                        self.host.run(Hook::Deconfig);
                    }
                    return Ok(0);
                }
            };
            if link != self.link {
                self.refresh(link)?;
                reopen = None;
                // Old datagrams belong to the previous listener. Control
                // signals belong to the client: in Released a discarded
                // SIGUSR1 could leave us asleep forever.
                if matches!(wake, Wake::Datagram(_)) {
                    continue;
                }
            }
            if let Some(lease) = self.state.lease()
                && now >= lease.expires
            {
                self.lose(Some(lease.binding.ip.ip()))?;
                reopen = None;
                continue;
            }
            if reopen.is_some_and(|t| now >= t) {
                self.listen(self.state.listener())?;
                reopen = None;
            }
            match wake {
                Wake::Timeout if self.state.deadline().is_some_and(|at| now >= at) => {
                    reopen = None;
                    if let Some(code) = self.tick()? {
                        return Ok(code);
                    }
                }
                Wake::Renew => {
                    self.manual()?;
                    if self.state.listener() == Listen::None {
                        reopen = None;
                    }
                }
                Wake::Datagram(n) => {
                    if let Some(code) = self.receive(&buf[..n])? {
                        return Ok(code);
                    }
                }
                _ => (),
            }
        }
    }
}
