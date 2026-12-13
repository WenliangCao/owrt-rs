//! RFC 4861/4191/8106 RA receive path. Route identity deliberately excludes
//! mutable attributes. Holdoff suppresses only small, finite extensions;
//! withdrawals, deprecation and preference changes are never held back.
use crate::config::RaPolicy;
use crate::wire::{
    Deadline, Lifetimes, MAX_STATE, Prefix, Time, ip, name_into, portal, u16be, u32be,
};
use std::net::Ipv6Addr;

const MANAGED_OR_OTHER: u8 = 0xc0;
const ENTRY_COST: usize = 60; // pinned LP64 ABI: sizeof(struct odhcp6c_entry)

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Preference {
    High,
    Medium,
    Low,
}
impl Preference {
    /// RFC 4191 §2: 10 is reserved. The header treats it as Medium;
    /// route information options with this encoding are ignored.
    fn parse(flags: u8) -> Option<Self> {
        match flags & 0x18 {
            0x08 => Some(Self::High),
            0x00 => Some(Self::Medium),
            0x18 => Some(Self::Low),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NextHop {
    Direct,
    Via {
        router: Ipv6Addr,
        preference: Preference,
        flags: u8,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Route {
    pub prefix: Prefix,
    next: NextHop,
}
impl Route {
    pub fn via(prefix: Prefix, router: Ipv6Addr, preference: Preference, flags: u8) -> Self {
        let flags = if prefix.len() == 0 {
            flags & MANAGED_OR_OTHER
        } else {
            0
        };
        Self {
            prefix,
            next: NextHop::Via {
                router,
                preference,
                flags,
            },
        }
    }
    pub fn gateway(self) -> Option<Ipv6Addr> {
        match self.next {
            NextHop::Direct => None,
            NextHop::Via { router, .. } => Some(router),
        }
    }
    pub fn metric(self) -> u16 {
        match self.next {
            NextHop::Direct => 256,
            NextHop::Via { preference, .. } => match preference {
                Preference::High => 384,
                Preference::Medium => 512,
                Preference::Low => 640,
            },
        }
    }
    fn flags(self) -> u8 {
        match self.next {
            NextHop::Direct => 0,
            NextHop::Via { flags, .. } => flags,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Record<T> {
    pub value: T,
    pub times: Lifetimes,
}

trait Identity: Eq {
    fn same(&self, other: &Self) -> bool {
        self == other
    }
    fn charge(&self) -> usize {
        ENTRY_COST
    }
}
impl Identity for Route {
    fn same(&self, other: &Self) -> bool {
        self.prefix == other.prefix && self.gateway() == other.gateway()
    }
}
impl Identity for Ipv6Addr {}
impl Identity for (Ipv6Addr, Ipv6Addr) {}
impl Identity for (Ipv6Addr, String) {
    fn charge(&self) -> usize {
        ENTRY_COST + self.1.len().next_multiple_of(4)
    }
}

#[derive(Default, Clone, Debug, Eq, PartialEq)]
pub(crate) struct RouterState {
    pub routes: Vec<Record<Route>>,
    pub addresses: Vec<Record<Ipv6Addr>>,
    pub dns: Vec<Record<(Ipv6Addr, Ipv6Addr)>>,
    pub search: Vec<Record<(Ipv6Addr, String)>>,
    pub portal: Option<String>,
    pub hop_limit: u8,
    pub mtu: u32,
    pub reachable: u32,
    pub retransmit: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Update {
    pub stop_soliciting: bool,
    pub changed: bool,
}

fn keep<T>(list: &mut Vec<Record<T>>, now: Time) -> bool {
    let old = list.len();
    list.retain(|entry| entry.times.valid.at() > now);
    old != list.len()
}
/// Require monotonic extensions of both clocks relative to the *last
/// accepted* update. Comparing to the last packet would starve refreshes.
fn hold(old: Lifetimes, new: Lifetimes, now: Time, limit: u32) -> bool {
    fn small(old: Deadline, new: Deadline, now: Time, limit: u32) -> bool {
        let old = old.remaining(now);
        let new = new.remaining(now);
        // A holdoff larger than a short lifetime must not suppress all
        // refreshes up to withdrawal. An unchanged deadline (including
        // preferred=0 for DNS) still needs no publication.
        new != u32::MAX && new >= old && new - old < limit && (old > limit || new == old)
    }
    small(old.preferred, new.preferred, now, limit) && small(old.valid, new.valid, now, limit)
}

fn refresh<T>(entry: &mut Record<T>, times: Lifetimes, now: Time, limit: u32) -> bool {
    if hold(entry.times, times, now, limit) {
        return false;
    }
    entry.times = times;
    true
}

fn update<T: Identity>(
    list: &mut Vec<Record<T>>,
    value: T,
    times: Lifetimes,
    now: Time,
    holdoff: u32,
) -> bool {
    let expired = times.valid.at() <= now;
    let new = Record { value, times };
    if let Some(i) = list.iter().position(|old| old.value.same(&new.value)) {
        if expired {
            list.remove(i);
        } else if list[i].value == new.value {
            return refresh(&mut list[i], times, now, holdoff);
        } else {
            list[i] = new
        }
    } else {
        if expired
            || list.iter().map(|r| r.value.charge()).sum::<usize>() + new.value.charge() > MAX_STATE
        {
            return false;
        }
        list.push(new);
    }
    true
}

fn set<T: PartialEq>(old: &mut T, value: T) -> bool {
    if *old == value {
        return false;
    }
    *old = value;
    true
}
fn routable(ip: Ipv6Addr) -> bool {
    !ip.is_unicast_link_local() && !ip.is_loopback() && !ip.is_multicast()
}

/// Validate every ND option boundary before making the first state change.
#[derive(Clone, Copy)]
struct Nd<'a>(&'a [u8]);
impl<'a> Nd<'a> {
    fn parse(data: &'a [u8]) -> Option<Self> {
        let mut rest = data;
        while !rest.is_empty() {
            let len = usize::from(*rest.get(1)?) * 8;
            if len == 0 {
                return None;
            }
            rest = rest.get(len..)?;
        }
        Some(Self(data))
    }
}
impl<'a> Iterator for Nd<'a> {
    type Item = &'a [u8];
    fn next(&mut self) -> Option<Self::Item> {
        let n = usize::from(*self.0.get(1)?) * 8;
        let (opt, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(opt)
    }
}

fn rio(o: &[u8]) -> Option<(Prefix, Preference, u32)> {
    if o[0] != 24 || o.len() > 24 {
        return None;
    }
    let network = Prefix::partial(o[2], &o[8..])?;
    if !routable(network.ip()) {
        return None;
    }
    Some((network, Preference::parse(o[3])?, u32be(o, 4)?))
}
fn route_times(now: Time, ttl: u32) -> Lifetimes {
    let valid = Deadline::after(now, ttl);
    Lifetimes {
        valid,
        preferred: valid,
    }
}
fn dns_times(now: Time, ttl: u32) -> Lifetimes {
    Lifetimes {
        valid: Deadline::after(now, ttl),
        preferred: Deadline::after(now, 0),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Interface {
    pub id: [u8; 8],
    pub point_to_point: bool,
}

impl RouterState {
    pub fn next_expiry(&self) -> Time {
        self.routes
            .iter()
            .map(|r| r.times.valid)
            .chain(self.addresses.iter().map(|r| r.times.valid))
            .chain(self.dns.iter().map(|r| r.times.valid))
            .chain(self.search.iter().map(|r| r.times.valid))
            .min()
            .unwrap_or(Deadline::NEVER)
            .at()
    }
    pub fn expire(&mut self, now: Time) -> bool {
        keep(&mut self.routes, now)
            | keep(&mut self.addresses, now)
            | keep(&mut self.dns, now)
            | keep(&mut self.search, now)
    }
    pub fn advertises_dhcp(&self) -> bool {
        self.routes.iter().any(|e| e.value.flags() != 0)
    }
    pub fn receive(
        &mut self,
        now: Time,
        from: Ipv6Addr,
        hops: i32,
        data: &[u8],
        interface: Interface,
        policy: RaPolicy,
    ) -> Option<Update> {
        if hops != 255
            || !from.is_unicast_link_local()
            || !(16..=1500).contains(&data.len())
            || data[..2] != [134, 0]
        {
            return None;
        }
        let options = Nd::parse(&data[16..])?;
        let router_lifetime = u32::from(u16be(data, 6)?);
        let (reachable, retransmit) = (u32be(data, 8)?, u32be(data, 12)?);
        // RFC 4191 §3.1: ::/0 RIO overrides the RA header. Apply just the
        // final value to avoid an artificial default-route change per packet.
        let mut default_preference = Preference::parse(data[5]).unwrap_or(Preference::Medium);
        let mut default_ttl = router_lifetime;
        for o in options {
            if let Some((network, priority, ttl)) = rio(o)
                && network.len() == 0
            {
                default_preference = priority;
                default_ttl = ttl;
            }
        }
        let default_route = Route::via(
            Prefix::new(Ipv6Addr::UNSPECIFIED, 0)?,
            from,
            default_preference,
            data[5],
        );
        let limit = policy.holdoff;
        let mut changed = self.expire(now);
        changed |= update(
            &mut self.routes,
            default_route,
            route_times(now, default_ttl),
            now,
            limit,
        );
        if data[4] != 0 {
            changed |= set(&mut self.hop_limit, data[4])
        }
        if (1..=3600000).contains(&reachable) {
            changed |= set(&mut self.reachable, reachable)
        }
        if (1..=60000).contains(&retransmit) {
            changed |= set(&mut self.retransmit, retransmit)
        }
        for o in options {
            // A checked ND option is always at least 8 bytes.
            let lifetime = u32::from_be_bytes([o[4], o[5], o[6], o[7]]);
            match o[0] {
                5 if o.len() == 8 && (1280..=65535).contains(&lifetime) => {
                    changed |= set(&mut self.mtu, lifetime)
                }
                24 => {
                    if let Some((prefix, metric, ttl)) = rio(o)
                        && prefix.len() != 0
                    {
                        changed |= update(
                            &mut self.routes,
                            Route::via(prefix, from, metric, 0),
                            route_times(now, ttl),
                            now,
                            limit,
                        );
                    }
                }
                3 if o.len() == 32 => {
                    let Some(network) = ip(o, 16)
                        .filter(|ip| routable(*ip))
                        .and_then(|ip| Prefix::new(ip, o[2]))
                    else {
                        continue;
                    };
                    let Some(times) = Lifetimes::new(
                        now,
                        u32::from_be_bytes([o[8], o[9], o[10], o[11]]),
                        lifetime,
                    ) else {
                        continue;
                    };
                    if o[3] & 0x80 != 0 && !interface.point_to_point {
                        changed |= update(
                            &mut self.routes,
                            Route {
                                prefix: network,
                                next: NextHop::Direct,
                            },
                            times,
                            now,
                            limit,
                        );
                    }
                    if o[3] & 0x40 != 0 && network.len() == 64 {
                        let mut addr = network.ip().octets();
                        addr[8..].copy_from_slice(&interface.id);
                        changed |=
                            update(&mut self.addresses, Ipv6Addr::from(addr), times, now, limit);
                    }
                }
                25 | 31 if o.len() > 8 => {
                    let ttl = if policy.limit_dns {
                        lifetime.min(router_lifetime)
                    } else {
                        lifetime
                    };
                    let times = dns_times(now, ttl);
                    if o[0] == 25 {
                        if !(o.len() - 8).is_multiple_of(16) {
                            continue;
                        }
                        for addr in crate::wire::ips(&o[8..]) {
                            changed |= update(&mut self.dns, (from, addr), times, now, limit);
                        }
                    } else {
                        let mut rest = &o[8..];
                        let mut scratch = [0; 255];
                        while let Some((domain, tail)) = name_into(rest, &mut scratch) {
                            rest = tail;
                            if domain.is_empty() {
                                continue;
                            }
                            if times.valid.at() > now
                                && let Some(previous) = self
                                    .search
                                    .iter_mut()
                                    .find(|e| e.value.0 == from && e.value.1 == domain)
                            {
                                changed |= refresh(previous, times, now, limit);
                            } else {
                                changed |= update(
                                    &mut self.search,
                                    (from, domain.to_owned()),
                                    times,
                                    now,
                                    limit,
                                );
                            }
                        }
                    }
                }
                37 if o.len() > 8 => {
                    let next = portal(&o[2..]);
                    if next != self.portal.as_deref() {
                        self.portal = next.map(str::to_owned);
                        changed = true
                    }
                }
                _ => (),
            }
        }
        if policy.limit_dns {
            let end = Deadline::after(now, router_lifetime);
            for (router, times) in self
                .dns
                .iter_mut()
                .map(|r| (r.value.0, &mut r.times))
                .chain(self.search.iter_mut().map(|r| (r.value.0, &mut r.times)))
            {
                if router == from && times.valid > end {
                    times.valid = end;
                    changed = true;
                }
            }
            self.expire(now);
        }
        Some(Update {
            stop_soliciting: router_lifetime > 0,
            changed,
        })
    }
}

/// Four solicitations, four seconds apart. Do not retain a stale alarm
/// after a non-zero router lifetime or after the link has been replaced.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Solicitations {
    attempt: u8,
    pub next: Option<Time>,
}
impl Solicitations {
    pub fn start(now: Time) -> Self {
        Self {
            attempt: 0,
            next: Some(now),
        }
    }
    pub fn take(&mut self, now: Time, mac: Option<[u8; 6]>) -> Option<([u8; 16], usize)> {
        if now < self.next? {
            return None;
        }
        let mut buf = [0; 16];
        buf[0] = 133;
        let mut len = 8;
        if self.attempt.is_multiple_of(2)
            && let Some(mac) = mac.filter(|m| *m != [0; 6])
        {
            buf[8..10].copy_from_slice(&[1, 1]);
            buf[10..].copy_from_slice(&mac);
            len = 16;
        }
        self.attempt += 1;
        self.next = (self.attempt < 4).then(|| now.later(4000));
        Some((buf, len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn packet(flags: u8, ttl: u16) -> Vec<u8> {
        let mut ra = vec![134, 0, 0, 0, 64, flags, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        ra[6..8].copy_from_slice(&ttl.to_be_bytes());
        ra
    }
    fn apply(state: &mut RouterState, at: u64, p: &[u8], holdoff: u32) -> Update {
        state
            .receive(
                Time(at * 1000),
                "fe80::1".parse().unwrap(),
                255,
                p,
                Interface {
                    id: 1u64.to_be_bytes(),
                    point_to_point: false,
                },
                RaPolicy {
                    holdoff,
                    ..Default::default()
                },
            )
            .unwrap()
    }
    #[test]
    fn material_refresh_is_independent_of_holdoff() {
        for old in [0, 8, 24, 128, 64] {
            for new in [0, 8, 24, 128, 64] {
                for now in [0, 10, 59, 60, 61] {
                    for ttl in [0, 1200, 1800, 1890] {
                        let mut s = RouterState::default();
                        apply(&mut s, 0, &packet(old, 1800), 60);
                        let changed = apply(&mut s, now, &packet(new, ttl), 60).changed;
                        let should = old != new || ttl != 1800 || now >= 60;
                        assert_eq!(changed, should, "{old} {new} {now} {ttl}");
                        if ttl == 0 {
                            assert!(s.routes.is_empty())
                        } else {
                            assert_eq!(s.routes.len(), 1);
                            assert_eq!(
                                s.routes[0].value.metric(),
                                match new {
                                    8 => 384,
                                    24 => 640,
                                    _ => 512,
                                }
                            );
                            assert_eq!(s.routes[0].value.flags(), new & 0xc0);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn bounded_route_model() {
        // Independent, absolute-seconds model. Each history has 3 RA
        // arrivals; vary preferences, M/O, expiry, deltas and withdrawals.
        let choices = [
            (0, 0),
            (0, 12),
            (8, 12),
            (24, 12),
            (16, 12),
            (128, 12),
            (64, 12),
            (0, 4),
            (0, 19),
        ];
        for hold in [0u32, 3, 10] {
            for delay in [0u64, 1, 3, 9, 10, 12] {
                for a in choices {
                    for b in choices {
                        for c in choices {
                            let mut state = RouterState::default();
                            let mut model = None::<(u64, u16, u8)>;
                            for (time, (flags, ttl)) in [(0, a), (delay, b), (2 * delay, c)] {
                                let mut p = packet(flags, ttl);
                                p[4] = 0; // do not also change hop-limit state
                                let metric = [512, 384, 512, 640][usize::from((flags >> 3) & 3)];
                                let new = (time + u64::from(ttl), metric, flags & 0xc0);
                                let silent = model.is_some_and(|(expiry, m, mo)| {
                                    time < expiry
                                        && metric == m
                                        && new.2 == mo
                                        && new.0 >= expiry
                                        && new.0 < expiry + u64::from(hold)
                                        && (new.0 == expiry || expiry - time > u64::from(hold))
                                });
                                let changed = if ttl == 0 {
                                    model.take().is_some()
                                } else if silent {
                                    false
                                } else {
                                    model = Some(new);
                                    true
                                };
                                assert_eq!(apply(&mut state, time, &p, hold).changed, changed);
                                assert_eq!(state.routes.len(), usize::from(model.is_some()));
                                assert_eq!(
                                    state.routes.first().map(|r| (
                                        r.times.valid.at().seconds(),
                                        r.value.metric(),
                                        r.value.flags()
                                    )),
                                    model
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn validated_vectors_have_bounded_state_and_reject_incomplete_options() {
        let mut state = RouterState::default();
        let iface = Interface {
            id: [0; 8],
            point_to_point: false,
        };
        for id in 1..=64u16 {
            let src = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, id);
            let mut adv = packet(8, 600);
            adv.extend_from_slice(&[25, 3, 0, 0, 0, 0, 1, 44]);
            adv.extend_from_slice(&Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, id).octets());
            let before = state.clone();
            for len in (0..adv.len()).filter(|n| *n != 16) {
                assert!(
                    state
                        .receive(Time(0), src, 255, &adv[..len], iface, RaPolicy::default())
                        .is_none()
                );
                assert_eq!(state, before);
            }
            state
                .receive(Time(0), src, 255, &adv, iface, RaPolicy::default())
                .unwrap();
        }
        assert_eq!((state.routes.len(), state.dns.len()), (17, 17));
        assert!(state.expire(Time(600000)));
        assert_eq!((state.routes.len(), state.dns.len()), (0, 0));
    }
    #[test]
    fn finite_holdoff_not_a_sliding_window() {
        let mut state = RouterState::default();
        for t in (0..=120).step_by(10) {
            assert_eq!(
                apply(&mut state, t, &packet(0, 1800), 60).changed,
                t % 60 == 0
            );
        }
        let mut p = packet(8, 1800);
        p.extend_from_slice(&[24, 1, 0, 24, 0, 0, 3, 132]);
        apply(&mut state, 130, &p, 60);
        assert_eq!(state.routes.len(), 1);
        assert_eq!(state.routes[0].value.metric(), 640);
        assert_eq!(state.routes[0].times.valid.remaining(Time(130000)), 900);
    }
    #[test]
    fn short_lived_routes_and_slaac_do_not_expire_during_holdoff() {
        let mut state = RouterState::default();
        let mut p = packet(0, 30);
        p.extend_from_slice(&[3, 4, 64, 192, 0, 0, 0, 30, 0, 0, 0, 20, 0, 0, 0, 0]);
        p.extend_from_slice(&"2001:db8:123::".parse::<Ipv6Addr>().unwrap().octets());
        for t in (0..=120).step_by(10) {
            assert!(apply(&mut state, t, &p, 60).changed);
            assert!(!apply(&mut state, t, &p, 60).changed);
            assert_eq!(state.next_expiry(), Time((t + 30) * 1000));
            assert_eq!(
                state.addresses[0].times.preferred.remaining(Time(t * 1000)),
                20
            );
        }
        assert!(!state.expire(Time(149000)));
        assert!(state.expire(Time(150000)));
        assert!(state.addresses.is_empty() && state.routes.is_empty());
    }
    #[test]
    fn validated_whole_packet_and_scoped_prefix() {
        let mut state = RouterState::default();
        let mut p = packet(128, 300);
        p.extend_from_slice(&[3, 4, 64, 192, 0, 0, 7, 8, 0, 0, 3, 132, 0, 0, 0, 0]);
        p.extend_from_slice(&"2001:db8:123::".parse::<Ipv6Addr>().unwrap().octets());
        assert!(apply(&mut state, 0, &p, 60).changed);
        assert!(state.advertises_dhcp());
        assert_eq!(state.addresses[0].value.to_string(), "2001:db8:123::1");
        assert_eq!(state.routes[1].value.metric(), 256);
        let before = state.clone();
        let iface = Interface {
            id: [0; 8],
            point_to_point: false,
        };
        p.push(1);
        for hops in [255, 64] {
            assert!(
                state
                    .receive(
                        Time(20000),
                        "fe80::2".parse().unwrap(),
                        hops,
                        &p,
                        iface,
                        RaPolicy::default()
                    )
                    .is_none()
            );
        }
        assert_eq!(state, before);
        p.pop();
        p[20..28].fill(0);
        assert!(apply(&mut state, 10, &p, 60).changed);
        assert!(state.addresses.is_empty());
    }
    #[test]
    fn rs_order_and_cancellation() {
        let mut rs = Solicitations::start(Time(0));
        for (i, len) in [16, 8, 16, 8].into_iter().enumerate() {
            let t = Time(4000 * i as u64);
            assert_eq!(rs.take(t, Some([2; 6])).unwrap().1, len);
            assert!(rs.take(t, Some([2; 6])).is_none());
        }
        assert_eq!(rs.next, None);
    }
}
