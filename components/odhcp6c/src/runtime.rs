//! One poll loop owns all mutable protocol state. Each burst has a fixed
//! budget. The driver receives time and link I/O explicitly, so the complete
//! scheduler can also be exercised with a deterministic offline transport.
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, RawFd};

use crate::bus::{Bus, Control};
use crate::client::{Action, Client, Step, Transmission};
use crate::config::{Config, Dhcp};
use crate::encode::{Identity, Xid};
use crate::event::View;
use crate::hooks::{Hooks, Timing};
use crate::link::Link;
use crate::ra::{Interface, RouterState, Solicitations};
use crate::receive::MAX_REPLY;
use crate::wire::Time;
use owrt_platform::odhcp6c::{Datagram, Endpoint, Signals, install_signals, take_signals};
use owrt_platform::unix::{PollFd, poll_once};

const NEVER: Time = Time(u64::MAX);
const BURST: usize = 16;

fn clock() -> Time {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    Time((t.tv_sec as u64) * 1000 + t.tv_nsec as u64 / 1_000_000)
}
fn timeout(now: Time, next: Time) -> i32 {
    if next == NEVER {
        -1
    } else {
        i32::try_from(next.since(now)).unwrap_or(i32::MAX)
    }
}
fn watch(fd: RawFd) -> PollFd {
    PollFd {
        fd,
        events: 1,
        revents: 0,
    }
}
fn random(file: &mut File) -> io::Result<[u8; 8]> {
    let mut bytes = [0; 8];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}
#[derive(Default)]
struct Ready {
    bus: bool,
    link: bool,
    ra: bool,
    dhcp: bool,
}
#[derive(Debug, Clone, Copy)]
enum Channel {
    Dhcp,
    Router,
}

trait Transport {
    fn random(&mut self) -> io::Result<[u8; 8]>;
    fn identity(&self, d: &Dhcp) -> Identity;
    fn reconfigure(&mut self, d: &Dhcp) -> io::Result<()>;
    fn carrier_changed(&mut self) -> io::Result<bool>;
    fn iid(&mut self) -> Option<[u8; 8]>;
    fn point_to_point(&self) -> bool;
    fn mac(&self) -> Option<[u8; 6]>;
    fn index(&self) -> u32;
    fn receive(&mut self, channel: Channel, buf: &mut [u8]) -> io::Result<Option<Datagram>>;
    fn send(&mut self, tx: Transmission, packet: &[u8]) -> io::Result<()>;
    fn solicit(&mut self, packet: &[u8]) -> io::Result<()>;
}
struct Linux<'a> {
    cfg: &'a Config,
    link: Link,
    udp: Endpoint,
    random: File,
    signals: RawFd,
}
impl Linux<'_> {
    fn wait(&self, bus: &Bus, next: Time) -> io::Result<Ready> {
        let mut fds = [
            watch(self.signals),
            watch(bus.fd()),
            watch(self.link.monitor.as_raw_fd()),
            watch(self.link.router.as_raw_fd()),
            watch(self.udp.as_raw_fd()),
        ];
        match poll_once(&mut fds, timeout(clock(), next)) {
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(Ready::default()),
            Err(e) => return Err(e),
        }
        if fds.iter().any(|fd| fd.revents & 32 != 0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Ready {
            bus: fds[1].revents != 0,
            link: fds[2].revents != 0,
            ra: fds[3].revents != 0,
            dhcp: fds[4].revents != 0,
        })
    }
}
impl Transport for Linux<'_> {
    fn random(&mut self) -> io::Result<[u8; 8]> {
        random(&mut self.random)
    }
    fn identity(&self, d: &Dhcp) -> Identity {
        self.link.identity(&self.cfg.device, d)
    }
    fn reconfigure(&mut self, d: &Dhcp) -> io::Result<()> {
        self.udp = Endpoint::dhcp(&self.cfg.device, d.class, d.priority)?;
        Ok(())
    }
    fn carrier_changed(&mut self) -> io::Result<bool> {
        self.link.changed(&mut [0; 8192])
    }
    fn iid(&mut self) -> Option<[u8; 8]> {
        self.link
            .iid(self.cfg.ra.iid, &mut || random(&mut self.random))
    }
    fn point_to_point(&self) -> bool {
        self.link.point_to_point()
    }
    fn mac(&self) -> Option<[u8; 6]> {
        self.link.mac()
    }
    fn index(&self) -> u32 {
        self.link.index
    }
    fn receive(&mut self, channel: Channel, buf: &mut [u8]) -> io::Result<Option<Datagram>> {
        match channel {
            Channel::Dhcp => self.udp.receive(buf),
            Channel::Router => self.link.router.receive(buf),
        }
    }
    fn send(&mut self, tx: Transmission, packet: &[u8]) -> io::Result<()> {
        self.link
            .transmit(&self.cfg.device, &self.udp, tx.destination, packet)
    }
    fn solicit(&mut self, packet: &[u8]) -> io::Result<()> {
        self.link.solicit(packet)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RouterPhase {
    Awaiting,
    Seen,
    // This transaction exists because an M/O RA changed the SLAAC set.
    Reacquiring,
}

struct Driver<'a> {
    cfg: &'a Config,
    base: Dhcp,
    client: Client,
    ra: RouterState,
    // Same lifetime as this interface's RA table. A DHCP restart or
    // carrier cycle does not retire SLAAC addresses derived with this IID.
    iid: Option<[u8; 8]>,
    router_phase: RouterPhase,
    rs: Solicitations,
    bus: Bus,
    hooks: Hooks,
    tx: Vec<u8>,
    entropy_retry: Time,
}
impl<'a> Driver<'a> {
    fn new(cfg: &'a Config, now: Time, id: Identity) -> Self {
        Self {
            cfg,
            base: cfg.dhcp.clone(),
            client: Client::new(now, cfg.dhcp.clone(), id),
            ra: RouterState::default(),
            iid: None,
            router_phase: RouterPhase::Awaiting,
            rs: Solicitations::start(now),
            bus: Bus::default(),
            hooks: Hooks::default(),
            tx: Vec::with_capacity(256),
            entropy_retry: Time(0),
        }
    }
    fn next(&self) -> Time {
        self.client
            .next()
            .max(self.entropy_retry)
            .min(self.rs.next.unwrap_or(NEVER))
            .min(self.hooks.next())
            .min(self.bus.next())
            .min(self.ra.next_expiry())
    }
    fn publish(&mut self, now: Time, action: Action) {
        let timing = match action {
            Action::Router
                if self.router_phase == RouterPhase::Awaiting && !self.client.is_bound() =>
            {
                Timing::AwaitPeer
            }
            Action::Router => Timing::Accumulate,
            // Both inputs are here. A duplicate RDNSS refresh may correctly
            // be held off, so it cannot be the trigger for this publication.
            Action::Bound
                if self.router_phase == RouterPhase::Reacquiring
                    && self.ra.advertises_dhcp()
                    && !self.ra.addresses.is_empty() =>
            {
                Timing::Immediate
            }
            Action::Bound | Action::Informed => Timing::AwaitPeer,
            _ => Timing::Immediate,
        };
        if (action == Action::Router && self.router_phase == RouterPhase::Awaiting)
            || (matches!(action, Action::Bound | Action::Informed)
                && self.router_phase == RouterPhase::Reacquiring)
        {
            self.router_phase = RouterPhase::Seen;
        }
        match action {
            Action::Bound => self.cfg.log(
                5,
                format_args!("entering stateful-mode on {}", self.cfg.device),
            ),
            Action::Informed => self.cfg.log(
                5,
                format_args!("entering stateless-mode on {}", self.cfg.device),
            ),
            _ => self
                .cfg
                .log(7, format_args!("{} on {}", action.name(), self.cfg.device)),
        }
        if let Some(script) = self.cfg.script.as_deref()
            && let Err(e) = self.hooks.submit(
                now,
                action,
                timing,
                View::new(&self.client, &self.ra),
                script,
                &self.cfg.device,
            )
        {
            self.cfg.log(3, format_args!("Failed to execute hook: {e}"));
        }
        self.bus.notify(now, action, &self.client, &self.ra);
    }
    fn service_hooks(&mut self, now: Time) {
        if let Some(script) = self.cfg.script.as_deref()
            && let Err(e) = self.hooks.service(now, script, &self.cfg.device)
        {
            self.cfg.log(3, format_args!("Failed to run hook: {e}"));
        }
    }
    fn transmit(&mut self, io: &mut impl Transport, packet: Transmission) {
        let result = io.send(packet, &self.tx);
        self.client.stats.transmit(packet.kind, result.is_ok());
        if let Err(e) = result {
            self.cfg.log(
                3,
                format_args!("Failed to send {:?} message ({e})", packet.kind),
            );
        }
    }
    fn unbind(&mut self, io: &mut impl Transport, now: Time, release: bool) {
        let was_bound = self.client.is_bound();
        let id = if was_bound && release {
            io.random().ok().map(|b| Xid([b[0], b[1], b[2]]))
        } else {
            None
        };
        let packet = self
            .client
            .stop(now, id.is_some(), id.unwrap_or(Xid([0; 3])), &mut self.tx);
        if was_bound {
            self.publish(now, Action::Unbound)
        }
        if let Some(packet) = packet {
            self.transmit(io, packet)
        }
    }
    fn reset(&mut self, now: Time, io: &impl Transport) {
        self.client
            .reset(now, self.base.clone(), io.identity(&self.base));
        self.cfg.log(
            5,
            format_args!("(re)starting transaction on {}", self.cfg.device),
        );
    }
    fn restart(&mut self, io: &mut impl Transport, now: Time) -> io::Result<()> {
        // SIGUSR2 releases even with -k, which suppresses only exit release.
        self.unbind(io, now, true);
        io.reconfigure(&self.base)?;
        self.reset(now, io);
        self.entropy_retry = Time(0);
        Ok(())
    }
    fn drive(&mut self, io: &mut impl Transport, now: Time) {
        if let Some((packet, n)) = self.rs.take(now, io.mac())
            && let Err(e) = io.solicit(&packet[..n])
        {
            self.cfg.log(3, format_args!("Failed to send RS ({e})"));
        }
        if now < self.entropy_retry {
            return;
        }
        match self.client.drive(now, &mut || io.random(), &mut self.tx) {
            Ok(Step::Idle) => (),
            Ok(Step::Notify(action)) => self.transaction_event(io, now, action),
            Ok(Step::Send(packet)) => self.transmit(io, packet),
            Err(e) => {
                // Do not advance the attempt or invent a transaction ID.
                self.cfg.log(3, format_args!("Waiting for entropy: {e}"));
                self.entropy_retry = now.later(1000);
            }
        }
    }
    fn routers(&mut self, io: &mut impl Transport, now: Time, ready: bool) -> io::Result<bool> {
        let old_prefixes = self.ra.addresses.len();
        let mut changed = self.ra.expire(now);
        if ready {
            if self.iid.is_none() {
                self.iid = io.iid();
            }
            let interface = self.iid.map(|id| Interface {
                id,
                point_to_point: io.point_to_point(),
            });
            let mut buf = [0; 1500];
            for _ in 0..BURST {
                let Some(meta) = datagram(io, Channel::Router, &mut buf)? else {
                    break;
                };
                let (Some(interface), Some(hops)) = (interface, meta.hops) else {
                    continue;
                };
                if meta.interface != io.index() {
                    continue;
                }
                if let Some(update) = self.ra.receive(
                    now,
                    meta.source,
                    hops,
                    &buf[..meta.length],
                    interface,
                    self.cfg.ra,
                ) {
                    if update.stop_soliciting {
                        self.rs.next = None
                    }
                    changed |= update.changed;
                }
            }
        }
        // Treat a burst as one coherent observation. A prefix introduced and
        // withdrawn in the same drain must not tear down the DHCP lease.
        if self.router_phase == RouterPhase::Reacquiring
            && (self.ra.addresses.is_empty() || !self.ra.advertises_dhcp())
        {
            // A later unrelated RA must not revive an abandoned pairing.
            self.router_phase = RouterPhase::Seen;
        }
        let restart = old_prefixes != self.ra.addresses.len() && self.ra.advertises_dhcp();
        if restart && self.client.is_bound() {
            // The very next action is unbound. Retain the bus event, but do
            // not launch a pending bound script with a lease we are releasing.
            self.bus.notify(now, Action::Router, &self.client, &self.ra);
            self.router_phase = RouterPhase::Seen;
        } else if changed && (self.client.is_bound() || self.base.slaac) {
            self.publish(now, Action::Router)
        }
        Ok(restart)
    }
    fn transaction_event(&mut self, io: &impl Transport, now: Time, action: Action) {
        self.publish(now, action);
        if action == Action::Unbound {
            self.reset(now, io);
        }
    }
    fn packets(&mut self, io: &mut impl Transport, now: Time) -> io::Result<()> {
        let mut buf = [0; MAX_REPLY];
        for _ in 0..BURST {
            let Some(meta) = datagram(io, Channel::Dhcp, &mut buf)? else {
                break;
            };
            if meta.interface != io.index()
                || meta.source.is_unspecified()
                || meta.source.is_multicast()
                || meta.port != 547
            {
                self.client.stats.discard();
                continue;
            }
            if let Some(action) =
                self.client
                    .receive(now, meta.source, meta.destination, &buf[..meta.length])
            {
                self.transaction_event(io, now, action);
            }
        }
        Ok(())
    }
    /// Stop has precedence over simultaneous renew, release and data. A
    /// reset invalidates readiness sampled from the previous UDP endpoint.
    fn turn(
        &mut self,
        io: &mut impl Transport,
        now: Time,
        ready: Ready,
        signals: Signals,
    ) -> io::Result<bool> {
        if signals.stop {
            return Ok(false);
        }
        // A ready RA may replace the lease, and a fresh Reply may supersede
        // a due RA snapshot. Only defer service in these two overlap windows.
        let due = signals.child || now >= self.hooks.next();
        let defer = due
            && ((ready.ra && self.client.is_bound())
                || (ready.dhcp && self.router_phase == RouterPhase::Reacquiring));
        if due && !defer {
            self.service_hooks(now)
        }
        let control = if ready.bus || self.bus.next() <= now {
            self.bus
                .service(now, &mut self.base, &mut self.client, &self.ra)
        } else {
            Control::None
        };
        let carrier = ready.link && io.carrier_changed()?;
        if carrier {
            self.router_phase = RouterPhase::Awaiting;
            self.rs = Solicitations::start(now);
        }
        let restart = self.routers(io, now, ready.ra)?;
        let external = signals.restart || control == Control::Restart || carrier;
        if external || restart {
            let paired = !external
                && (self.client.is_bound() || self.router_phase == RouterPhase::Reacquiring)
                && !self.ra.addresses.is_empty();
            self.restart(io, now)?;
            if paired {
                self.router_phase = RouterPhase::Reacquiring;
            } else if self.router_phase == RouterPhase::Reacquiring {
                self.router_phase = RouterPhase::Seen;
            }
        } else {
            if signals.renew || control == Control::Renew {
                self.client.renew(now)
            }
            if ready.dhcp {
                self.packets(io, now)?
            }
        }
        self.drive(io, now);
        if defer {
            self.service_hooks(now)
        }
        Ok(true)
    }
}
/// An invalid frame consumes one turn's queue budget; it must not become
/// an unbounded drain loop or block another descriptor.
fn datagram(
    io: &mut impl Transport,
    kind: Channel,
    buf: &mut [u8],
) -> io::Result<Option<Datagram>> {
    match io.receive(kind, buf) {
        Ok(v) => Ok(v),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::Interrupted
                    | io::ErrorKind::WouldBlock
                    | io::ErrorKind::ConnectionRefused
                    | io::ErrorKind::NetworkUnreachable
                    | io::ErrorKind::HostUnreachable
            ) =>
        {
            Ok(None)
        }
        Err(e) if e.raw_os_error() == Some(105) => Ok(None), // ENOBUFS
        Err(e) => Err(e),
    }
}
pub(crate) fn run(c: &Config) -> Result<(), (u8, io::Error)> {
    let init = |e| (4, e);
    let mut io = Linux {
        cfg: c,
        signals: install_signals().map_err(init)?,
        random: File::open("/dev/urandom").map_err(init)?,
        link: Link::new(&c.device).map_err(init)?,
        udp: Endpoint::dhcp(&c.device, c.dhcp.class, c.dhcp.priority).map_err(|e| (1, e))?,
    };
    let mut d = Driver::new(c, clock(), io.identity(&c.dhcp));
    d.bus.reconnect(&c.device, clock());
    d.publish(clock(), Action::Started);
    c.log(5, format_args!("(re)starting transaction on {}", c.device));
    let mut ready = Ready::default();
    let result = loop {
        match d.turn(&mut io, clock(), ready, take_signals()) {
            Ok(true) => (),
            Ok(false) => break Ok(()),
            Err(e) => break Err((1, e)),
        }
        d.bus.reconnect(&c.device, clock());
        ready = match io.wait(&d.bus, d.next()) {
            Ok(r) => r,
            Err(e) => break Err((1, e)),
        };
    };
    d.unbind(&mut io, clock(), d.base.release);
    d.publish(clock(), Action::Stopped);
    // Give an outgoing hook time to relinquish ownership. As with execv
    // upstream, a successfully launched "stopped" hook may outlive us.
    let end = clock().later(2500);
    while d.hooks.awaiting_launch() && clock() < end {
        let now = clock();
        let _ = poll_once(
            &mut [watch(io.signals)],
            timeout(now, d.hooks.next().min(end)),
        );
        take_signals();
        d.service_hooks(clock());
    }
    result
}

#[cfg(test)]
#[path = "simulation.rs"]
mod tests;
