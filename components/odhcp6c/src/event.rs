//! Projection of protocol state onto the existing two OpenWrt interfaces.
//! No interpretation of netifd actions or duplicate event-processing layer.
use std::borrow::Cow;
use std::fmt::{Display, Write as _};
use std::net::{Ipv4Addr, Ipv6Addr};

use crate::client::Client;
use crate::lease::{Binding, Bindings};
use crate::ra::RouterState;
use crate::receive::Services;
use crate::wire::{Options, Prefix, Time, at, hex, ip, ips, names, u16be};
use owrt_ubus::BlobBuf;

pub(crate) type Environment = Vec<(Cow<'static, str>, String)>;

/// An immutable, time-independent snapshot for a delayed script. No socket,
/// authentication state, mutable transaction or executable is captured.
pub(crate) struct Snapshot {
    source: Option<Ipv6Addr>,
    services: Services,
    leases: Option<Bindings>,
    ra: RouterState,
}
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    source: Option<Ipv6Addr>,
    services: &'a Services,
    leases: Option<&'a Bindings>,
    ra: &'a RouterState,
}
impl Snapshot {
    pub fn view(&self) -> View<'_> {
        View {
            source: self.source,
            services: &self.services,
            leases: self.leases.as_ref(),
            ra: &self.ra,
        }
    }
}
impl<'a> View<'a> {
    pub fn new(client: &'a Client, ra: &'a RouterState) -> Self {
        Self {
            source: client.source,
            services: &client.services,
            leases: client.leases(),
            ra,
        }
    }
    /// Leases the peer ended with a zero lifetime, if there are any.
    pub fn withdrawn(self, now: Time) -> Option<Bindings> {
        let mut ended = self.leases?.clone();
        ended.addresses.retain(|a| a.lifetime.valid.at() <= now);
        ended.delegated.retain(|p| p.lifetime.valid.at() <= now);
        (ended.count() > 0).then_some(ended)
    }
    /// The client forgets a fully withdrawn lease at once. Show it again to
    /// a callback that has not been told, but never over a current lease.
    pub fn or_withdrawn(mut self, ended: Option<&'a Bindings>) -> Self {
        self.leases = self.leases.or(ended);
        self
    }
    pub fn snapshot(self) -> Snapshot {
        Snapshot {
            source: self.source,
            services: self.services.clone(),
            leases: self.leases.cloned(),
            ra: self.ra.clone(),
        }
    }
    pub fn env(self, now: Time) -> Environment {
        let mut env = Vec::with_capacity(24);
        self.project(now, &mut Sink::Script(&mut env));
        env
    }
    pub fn blob(self, now: Time, label: &str) -> BlobBuf {
        let mut b = BlobBuf::new();
        b.msg_string("DHCPV6_STATE", label);
        self.project(now, &mut Sink::Bus(&mut b));
        b
    }
    fn project(self, now: Time, out: &mut Sink<'_>) {
        let s = self.services;
        let r = self.ra;
        out.strings("SERVER", self.source.into_iter(), false);
        for (key, data) in [("RDNSS", &s.dns), ("SNTP_IP", &s.sntp), ("NTP_IP", &s.ntp)] {
            out.strings(key, ips(data), false);
        }
        out.strings("NTP_FQDN", names(&s.ntp_names), true);
        out.strings("SIP_IP", ips(&s.sip), false);
        for (key, data) in [
            ("DOMAINS", &s.search),
            ("SIP_DOMAIN", &s.sip_domain),
            ("AFTR", &s.aftr),
        ] {
            out.strings(key, names(data), true);
        }
        for (kind, data) in [Map::E, Map::T, Map::Light].into_iter().zip(&s.s46) {
            if !data.is_empty()
                && let Some(options) = Options::parse(data)
            {
                out.map(kind, options);
            }
        }
        if let Some(uri) = s.portal.as_ref().or(r.portal.as_ref()) {
            out.string("CAPTIVE_PORTAL_URI".into(), uri.clone());
        }
        if let Some(opts) = Options::parse(&s.custom) {
            for o in opts {
                out.string(format!("OPTION_{}", o.code).into(), hex(o.data))
            }
        }
        if let Some(l) = self.leases {
            out.entries(
                "PREFIXES",
                l.delegated.iter().map(|b| Entry::Prefix {
                    network: b.value.network,
                    times: Times::from_lease(b, now),
                    iaid: b.id.0,
                    excluded: b.value.excluded,
                }),
            );
            out.entries(
                "ADDRESSES",
                l.addresses
                    .iter()
                    .filter(|b| b.lifetime.valid.at() > now)
                    .map(|b| Entry::Address {
                        ip: b.value,
                        len: 128,
                        times: Times::from_lease(b, now),
                    }),
            );
        }
        out.entries(
            "RA_ADDRESSES",
            r.addresses
                .iter()
                .filter(|a| a.times.valid.at() > now)
                .map(|a| Entry::Address {
                    ip: a.value,
                    len: 64,
                    times: Times {
                        preferred: a.times.preferred.remaining(now),
                        valid: a.times.valid.remaining(now),
                        t1: 0,
                        t2: 0,
                    },
                }),
        );
        out.entries(
            "RA_ROUTES",
            r.routes
                .iter()
                .filter(|a| a.times.valid.at() > now)
                .map(|a| Entry::Route {
                    network: a.value.prefix,
                    gateway: a.value.gateway(),
                    valid: a.times.valid.remaining(now),
                    metric: a.value.metric(),
                }),
        );
        out.entries(
            "RA_DNS",
            r.dns
                .iter()
                .filter(|a| a.times.valid.at() > now)
                .map(|a| Entry::Host(a.value.1)),
        );
        out.strings(
            "RA_DOMAINS",
            r.search
                .iter()
                .filter(|a| a.times.valid.at() > now)
                .map(|a| &a.value.1),
            false,
        );
        for (k, v) in [
            ("RA_HOPLIMIT", u32::from(r.hop_limit)),
            ("RA_MTU", r.mtu),
            ("RA_REACHABLE", r.reachable),
            ("RA_RETRANSMIT", r.retransmit),
        ] {
            match out {
                Sink::Bus(b) => {
                    b.msg_u32(k, v);
                }
                Sink::Script(env) => env.push((k.into(), v.to_string())),
            }
        }
        out.string("PASSTHRU".into(), hex(&s.passthru));
    }
}
#[derive(Clone, Copy)]
struct Times {
    preferred: u32,
    valid: u32,
    t1: u32,
    t2: u32,
}
impl Times {
    fn from_lease<T>(b: &Binding<T>, now: Time) -> Self {
        Self {
            preferred: b.lifetime.preferred.remaining(now),
            valid: b.lifetime.valid.remaining(now),
            t1: b.renew.remaining(now),
            t2: b.rebind.remaining(now),
        }
    }
    fn blob(self, b: &mut BlobBuf) {
        b.msg_u32("valid", self.valid)
            .msg_u32("preferred", self.preferred)
            .msg_u32("t1", self.t1)
            .msg_u32("t2", self.t2);
    }
}
impl Display for Times {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{},{},{},{}",
            self.preferred, self.valid, self.t1, self.t2
        )
    }
}
#[derive(Clone, Copy)]
enum Entry {
    Host(Ipv6Addr),
    Address {
        ip: Ipv6Addr,
        len: u8,
        times: Times,
    },
    Route {
        network: Prefix,
        gateway: Option<Ipv6Addr>,
        valid: u32,
        metric: u16,
    },
    Prefix {
        network: Prefix,
        times: Times,
        iaid: u32,
        excluded: Option<Prefix>,
    },
}
impl Display for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Host(ip) => write!(f, "{ip}")?,
            Self::Address { ip, len, times } => write!(f, "{ip}/{len},{times}")?,
            Self::Route {
                network,
                gateway,
                valid,
                metric,
            } => {
                write!(f, "{network},")?;
                if let Some(g) = gateway {
                    write!(f, "{g}")?
                }
                write!(f, ",{valid},{metric}")?;
            }
            Self::Prefix {
                network,
                times,
                iaid,
                excluded,
            } => {
                write!(f, "{network},{times}")?;
                if iaid != 1 {
                    write!(f, ",class={iaid:08x}")?
                }
                if let Some(x) = excluded {
                    write!(f, ",excluded={x}")?
                }
            }
        }
        Ok(())
    }
}
impl Entry {
    fn blob(self, b: &mut BlobBuf) {
        let (target, len) = match self {
            Self::Host(ip) => (ip, None),
            Self::Address { ip, len, .. } => (ip, Some(len)),
            Self::Prefix { network, .. } | Self::Route { network, .. } => {
                (network.ip(), Some(network.len()))
            }
        };
        b.msg_string("target", &target.to_string());
        if let Some(length) = len {
            b.msg_u32("length", u32::from(length));
        }
        match self {
            Self::Host(_) => (),
            Self::Address { times, .. } => times.blob(b),
            Self::Route {
                gateway,
                valid,
                metric,
                ..
            } => {
                if let Some(g) = gateway {
                    b.msg_string("router", &g.to_string());
                }
                b.msg_u32("valid", valid)
                    .msg_u32("priority", u32::from(metric));
            }
            Self::Prefix {
                times,
                iaid,
                excluded,
                ..
            } => {
                times.blob(b);
                if iaid != 1 {
                    b.msg_u32("iaid", iaid);
                }
                if let Some(x) = excluded {
                    b.msg_string("excluded", &x.ip().to_string())
                        .msg_u32("excluded_length", u32::from(x.len()));
                }
            }
        }
    }
}

fn joined(items: impl Iterator<Item = impl Display>) -> String {
    let mut list = String::new();
    for x in items {
        if !list.is_empty() {
            list.push(' ')
        }
        let _ = write!(list, "{x}");
    }
    list
}
enum Sink<'a> {
    Script(&'a mut Environment),
    Bus(&'a mut BlobBuf),
}
impl Sink<'_> {
    fn string(&mut self, key: Cow<'static, str>, value: String) {
        match self {
            Self::Script(env) => env.push((key, value)),
            Self::Bus(b) => {
                b.msg_string(&key, &value);
            }
        }
    }
    fn strings(
        &mut self,
        name: &'static str,
        items: impl Iterator<Item = impl Display>,
        named: bool,
    ) {
        match self {
            Self::Script(env) => env.push((name.into(), joined(items))),
            Self::Bus(b) => {
                let array = b.msg_open_array(name);
                for x in items {
                    b.msg_string(if named { name } else { "" }, &x.to_string());
                }
                b.msg_close(array);
            }
        }
    }
    fn entries(&mut self, name: &'static str, items: impl Iterator<Item = Entry>) {
        match self {
            Self::Script(env) => env.push((name.into(), joined(items))),
            Self::Bus(b) => {
                let array = b.msg_open_array(name);
                for x in items {
                    let table = b.msg_open_table(name);
                    x.blob(b);
                    b.msg_close(table);
                }
                b.msg_close(array);
            }
        }
    }
    fn map(&mut self, kind: Map, options: Options<'_>) {
        let (name, tag) = kind.names();
        let mut text = String::new();
        let array = if let Self::Bus(b) = self {
            Some(b.msg_open_array(name))
        } else {
            None
        };
        for option in options {
            let rule = Rule::decode(kind, option.code, option.data);
            match self {
                Self::Script(_) => {
                    if let Some(rule) = rule {
                        rule.text(&mut text, tag, kind, options)
                    }
                }
                Self::Bus(b) => {
                    // The pinned ABI includes an empty table per auxiliary option.
                    let table = b.msg_open_table("");
                    if let Some(rule) = rule {
                        rule.blob(b, tag, kind, options)
                    }
                    b.msg_close(table);
                }
            }
        }
        match self {
            Self::Script(env) => env.push((name.into(), text)),
            Self::Bus(b) => {
                if let Some(a) = array {
                    b.msg_close(a)
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Map {
    E,
    T,
    Light,
}
impl Map {
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::E => ("MAPE", "map-e"),
            Self::T => ("MAPT", "map-t"),
            Self::Light => ("LW4O6", "lw4o6"),
        }
    }
}
struct Rule<'a> {
    map: Option<(u8, u8)>,
    v4: Ipv4Addr,
    len: u8,
    v6: Prefix,
    params: Options<'a>,
}
enum Relay {
    Border(Ipv6Addr),
    Translation(Prefix),
}
fn relays(kind: Map, options: Options<'_>) -> impl Iterator<Item = Relay> {
    options.filter_map(move |o| match o.code {
        90 if kind != Map::T && o.data.len() == 16 => Some(Relay::Border(ip(o.data, 0)?)),
        91 if kind == Map::T => Some(Relay::Translation(Prefix::partial(
            *o.data.first()?,
            &o.data[1..],
        )?)),
        _ => None,
    })
}
impl<'a> Rule<'a> {
    fn decode(kind: Map, code: u16, d: &'a [u8]) -> Option<Self> {
        let (map, len, start) = match (kind, code) {
            (Map::Light, 92) => (None, 32, 0),
            (Map::E | Map::T, 89) if d.len() >= 8 && d[2] <= 32 => (Some((d[0], d[1])), d[2], 3),
            _ => return None,
        };
        let v4 = Ipv4Addr::from(at::<4>(d, start)?);
        let length = *d.get(start + 4)?;
        let v6 = Prefix::partial(length, &d[start + 5..])?;
        let params = Options::parse(&d[start + 5 + usize::from(length).div_ceil(8)..])?;
        Some(Self {
            map,
            v4,
            len,
            v6,
            params,
        })
    }
    fn ports(&self) -> impl Iterator<Item = (u8, u8, u16)> {
        self.params.filter_map(|o| {
            if o.code == 93 && o.data.len() == 4 {
                Some((o.data[0], o.data[1], u16be(o.data, 2)?))
            } else {
                None
            }
        })
    }
    fn text(&self, s: &mut String, tag: &str, kind: Map, options: Options<'_>) {
        if let Some((flags, ea)) = self.map {
            if flags & 1 != 0 {
                s.push_str("fmr,")
            }
            let _ = write!(s, "type={tag},ealen={ea},");
        } else {
            let _ = write!(s, "type={tag},");
        }
        let _ = write!(
            s,
            "prefix4len={},prefix6len={},ipv4prefix={},ipv6prefix={},",
            self.len,
            self.v6.len(),
            self.v4,
            self.v6.ip()
        );
        for (offset, len, id) in self.ports() {
            let _ = write!(s, "offset={offset},psidlen={len},psid={id},");
        }
        for relay in relays(kind, options) {
            match relay {
                Relay::Border(g) => {
                    let _ = write!(s, "br={g},");
                }
                Relay::Translation(p) => {
                    let _ = write!(s, "dmr={p},");
                }
            }
        }
        s.push(' ');
    }
    fn blob(&self, b: &mut BlobBuf, tag: &str, kind: Map, options: Options<'_>) {
        b.msg_string("ipv4prefix", &self.v4.to_string())
            .msg_string("ipv6prefix", &self.v6.ip().to_string());
        if let Some((flags, ea)) = self.map {
            b.msg_u32("fmr", u32::from(flags))
                .msg_string("type", tag)
                .msg_u32("ealen", u32::from(ea));
        } else {
            b.msg_string("type", tag);
        }
        b.msg_u32("prefix4len", u32::from(self.len))
            .msg_u32("prefix6len", u32::from(self.v6.len()));
        for (offset, len, id) in self.ports() {
            b.msg_u32("offset", u32::from(offset))
                .msg_u32("psidlen", u32::from(len))
                .msg_u32("psid", u32::from(id));
        }
        for relay in relays(kind, options) {
            match relay {
                Relay::Border(g) => {
                    b.msg_string("br", &g.to_string());
                }
                Relay::Translation(p) => {
                    b.msg_string("dmr", &p.ip().to_string())
                        .msg_u32("dmrprefix6len", u32::from(p.len()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lease::Delegation;
    use crate::ra::{Preference, Record, Route};
    use crate::wire::{Deadline, Iaid, Lifetimes, put};
    use owrt_ubus::blob::fields;
    use std::collections::BTreeMap;

    #[test]
    fn producer_contract() {
        let now = Time(0);
        let prefix = Prefix::new("2001:db8:3400::".parse().unwrap(), 56).unwrap();
        let mut leases = Bindings::default();
        for (id, preferred, valid) in [(0x23, 450, 900), (1, 0, 0)] {
            leases.delegated.push(Binding {
                id: Iaid(id),
                value: Delegation {
                    network: if id == 1 {
                        Prefix::new("2001:db8:3300::".parse().unwrap(), 56).unwrap()
                    } else {
                        prefix
                    },
                    excluded: (id != 1)
                        .then(|| Prefix::new("2001:db8:3400:ab::".parse().unwrap(), 64).unwrap()),
                },
                lifetime: Lifetimes::new(now, preferred, valid).unwrap(),
                renew: Deadline::after(now, preferred / 2),
                rebind: Deadline::after(now, preferred * 4 / 5),
            });
        }
        let mut s = Services::default();
        put(&mut s.custom, 65000, &[0, 1, 0xff]);
        let mut r = RouterState::default();
        r.routes.push(Record {
            value: Route::via(
                Prefix::new(Ipv6Addr::UNSPECIFIED, 0).unwrap(),
                "fe80::1".parse().unwrap(),
                Preference::High,
                0,
            ),
            times: Lifetimes::new(now, 1800, 1800).unwrap(),
        });
        let unbound = View {
            source: None,
            services: &s,
            leases: None,
            ra: &r,
        };
        let entry = View {
            leases: Some(&leases),
            ..unbound
        };
        let delayed = entry.snapshot();
        r.routes.clear();
        let env: BTreeMap<_, _> = delayed.view().env(Time(10000)).into_iter().collect();
        assert_eq!(
            env["PREFIXES"],
            "2001:db8:3400::/56,440,890,215,350,class=00000023,excluded=2001:db8:3400:ab::/64 2001:db8:3300::/56,0,0,0,0"
        );
        assert_eq!(env["RA_ROUTES"], "::/0,fe80::1,1790,384");
        assert_eq!(env["ADDRESSES"], "");
        assert_eq!(env["OPTION_65000"], "0001ff");
        let blob = delayed.view().blob(Time(10000), "BOUND_PROCESSING");
        let prefixes = fields(blob.payload())
            .find(|f| f.name == "PREFIXES")
            .unwrap();
        assert_eq!(prefixes.children().count(), 2);
        let unbound = View {
            source: None,
            services: &s,
            leases: None,
            ra: &r,
        };
        assert!(
            !unbound
                .env(now)
                .iter()
                .any(|(k, _)| matches!(k.as_ref(), "ADDRESSES" | "PREFIXES" | "MAPT"))
        );
    }
    #[test]
    fn s46_suboptions() {
        let mut s = Services::default();
        let mut rule = vec![1, 14, 24, 192, 0, 2, 0, 32, 32, 1, 13, 184];
        put(&mut rule, 93, &[6, 8, 0, 129]);
        put(&mut s.s46[1], 89, &rule);
        put(
            &mut s.s46[1],
            91,
            &[96, 0, 100, 255, 155, 0, 0, 0, 0, 0, 0, 0, 0],
        );
        let r = RouterState::default();
        let v = View {
            source: None,
            services: &s,
            leases: None,
            ra: &r,
        };
        let env: BTreeMap<_, _> = v.env(Time(0)).into_iter().collect();
        assert_eq!(
            env["MAPT"],
            "fmr,type=map-t,ealen=14,prefix4len=24,prefix6len=32,ipv4prefix=192.0.2.0,ipv6prefix=2001:db8::,offset=6,psidlen=8,psid=129,dmr=64:ff9b::/96, "
        );
        let b = v.blob(Time(0), "SOLICIT");
        let map = fields(b.payload()).find(|f| f.name == "MAPT").unwrap();
        assert_eq!(
            map.children()
                .next()
                .unwrap()
                .children()
                .find(|f| f.name == "dmr")
                .unwrap()
                .as_str(),
            Some("64:ff9b::")
        );
    }
}
