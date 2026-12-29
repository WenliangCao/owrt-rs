//! A connection's identity never changes when a host name arrives.
//! Numeric filtering and lookup priority are independent of display order.
use js_sys::{Array, Object, Reflect};
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::num::NonZeroU16;
use wasm_bindgen::{JsCast, JsValue};

pub(super) fn field(obj: &JsValue, key: &str) -> JsValue {
    Reflect::get(obj, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn text(obj: &JsValue, key: &str) -> String {
    field(obj, key).as_string().unwrap_or_default()
}

fn number(obj: &JsValue, key: &str) -> u64 {
    field(obj, key).as_f64().unwrap_or_default() as u64
}

fn items(obj: &JsValue, key: &str) -> impl Iterator<Item = JsValue> {
    field(obj, key)
        .dyn_into::<Array>()
        .ok()
        .into_iter()
        .flat_map(|a| a.into_iter())
}

fn properties(obj: &JsValue) -> impl Iterator<Item = (String, JsValue)> {
    obj.dyn_ref::<Object>()
        .into_iter()
        .flat_map(Object::keys)
        .filter_map(|key| {
            let name = key.as_string()?;
            Some((name, Reflect::get(obj, &key).ok()?))
        })
}

struct Endpoint {
    ip: String,
    port: Option<NonZeroU16>,
}

impl Endpoint {
    fn read(obj: &JsValue, addr: &str, port: &str) -> Option<Self> {
        let ip = text(obj, addr);
        ip.parse::<IpAddr>().ok()?;
        let port = u16::try_from(number(obj, port))
            .ok()
            .and_then(NonZeroU16::new);
        Some(Self { ip, port })
    }

    fn display(&self, proto: &str, names: Option<&Names>) -> String {
        let mut value = match names.and_then(|n| n.known.get(&self.ip)) {
            Some(Name::Found(name)) => name.clone(),
            _ if self.ip.contains(':') => format!("[{}]", self.ip),
            _ => self.ip.clone(),
        };
        if let Some(port) = self.port {
            value.push(':');
            if let Some(service) = names.and_then(|n| n.services.get(&format!("{port}/{proto}"))) {
                value.push_str(service);
            } else {
                value.push_str(&port.to_string());
            }
        }
        value
    }
}

pub(super) struct Flow {
    net: String,
    protocol: String,
    from: Endpoint,
    to: Endpoint,
    pub(super) bytes: u64,
    pub(super) packets: u64,
}

impl Flow {
    // IP literals have already passed IpAddr::parse. They cannot contain
    // spaces. Keep the human name and counters out of the stable row key.
    pub(super) fn identity(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.from.ip,
            self.from.display(&self.protocol, None),
            self.to.display(&self.protocol, None),
            self.net,
            self.protocol
        )
    }

    pub(super) fn read(obj: JsValue) -> Option<Self> {
        let from = Endpoint::read(&obj, "src", "sport")?;
        let to = Endpoint::read(&obj, "dst", "dport")?;
        if from.ip == to.ip && matches!(from.ip.as_str(), "127.0.0.1" | "::1") {
            return None;
        }
        Some(Self {
            net: text(&obj, "layer3").to_ascii_uppercase(),
            protocol: text(&obj, "layer4").to_ascii_uppercase(),
            from,
            to,
            bytes: number(&obj, "bytes"),
            packets: number(&obj, "packets"),
        })
    }

    pub(super) fn columns(&self, names: Option<&Names>, filter: &str) -> Option<[String; 4]> {
        let from = self.from.display(&self.protocol, names);
        let to = self.to.display(&self.protocol, names);
        filter
            .split(' ')
            .all(|term| {
                term.eq_ignore_ascii_case(&self.net)
                    || term.eq_ignore_ascii_case(&self.protocol)
                    || self.from.ip.contains(term)
                    || self.to.ip.contains(term)
                    || from.contains(term)
                    || to.contains(term)
            })
            .then(|| [self.net.clone(), self.protocol.clone(), from, to])
    }
}

enum Name {
    Found(String),
    Retry(u8),
    Numeric,
}

#[derive(Default)]
pub(super) struct Names {
    services: BTreeMap<String, String>,
    known: BTreeMap<String, Name>,
    devices: BTreeMap<String, String>,
}

impl Names {
    pub(super) fn need_services(&self) -> bool {
        self.services.is_empty()
    }
    pub(super) fn need_hints(&self) -> bool {
        self.devices.is_empty()
    }

    pub(super) fn services(&mut self, raw: &str) {
        fn word(c: char) -> bool {
            c.is_ascii_alphanumeric() || c == '_'
        }
        for line in raw.lines() {
            let Some((service, rest)) = line.split_once(char::is_whitespace) else {
                continue;
            };
            if service.is_empty() || !service.chars().all(|c| word(c) || c == '-') {
                continue;
            }
            let Some((port, protocol)) = rest.trim_start().split_once('/') else {
                continue;
            };
            let Ok(port) = port.parse::<NonZeroU16>() else {
                continue;
            };
            let proto = protocol.split(|c| !word(c)).next().unwrap_or_default();
            if !proto.is_empty() {
                self.services.insert(
                    format!("{port}/{}", proto.to_ascii_uppercase()),
                    service.to_ascii_uppercase(),
                );
            }
        }
    }

    fn unresolved(&self, addr: &str) -> bool {
        matches!(self.known.get(addr), None | Some(Name::Retry(_)))
    }

    // The cap applies *before* consulting leases. It must not expand to
    // cover more traffic when a prior source resolves a name.
    pub(super) fn queue(&mut self, flows: &[Flow]) -> Vec<String> {
        const BATCH: usize = 100;
        let mut seen = BTreeSet::new();
        let mut addresses = Vec::new();
        // A tab may stay open across many disjoint client populations.
        // Keep the two endpoints per flow and one batch of slack, not a
        // permanent address book. Never expire an active retry counter.
        let trim = self.known.len() > 2 * flows.len() + BATCH;
        for ip in flows.iter().flat_map(|f| [&f.from.ip, &f.to.ip]) {
            if seen.insert(ip) && addresses.len() < BATCH && self.unresolved(ip) {
                addresses.push(ip.clone());
                if addresses.len() == BATCH && !trim {
                    break;
                }
            }
        }
        if trim {
            self.known.retain(|ip, _| seen.contains(ip));
        }
        addresses
    }

    pub(super) fn prune(&self, queue: &mut Vec<String>) {
        queue.retain(|addr| self.unresolved(addr));
    }

    pub(super) fn miss(&mut self, queue: &[String]) {
        for ip in queue {
            let entry = self.known.entry(ip.clone()).or_insert(Name::Retry(0));
            if let Name::Retry(attempts) = entry {
                if *attempts >= 3 {
                    *entry = Name::Numeric
                } else {
                    *attempts += 1
                }
            }
        }
    }

    fn record(&mut self, ip: String, name: &str) {
        if !name.is_empty() && self.unresolved(&ip) && ip.parse::<IpAddr>().is_ok() {
            self.known.insert(ip, Name::Found(name.to_owned()));
        }
    }

    pub(super) fn leases(&mut self, data: &JsValue) {
        for lease in items(data, "dhcp_leases").chain(items(data, "dhcp6_leases")) {
            if crate::value::active_lease_seconds(&field(&lease, "expires")).is_none() {
                continue;
            }
            let mut ip = text(&lease, "ipaddr");
            if ip.is_empty() {
                ip = text(&lease, "ip6addr")
            }
            self.record(ip, &text(&lease, "hostname"));
        }
    }

    pub(super) fn reverse(&mut self, data: &JsValue) {
        for (addr, name) in properties(data) {
            if let Some(name) = name.as_string() {
                self.record(addr, &name)
            }
        }
    }

    pub(super) fn hints(&mut self, data: &JsValue) {
        for (mac, hint) in properties(data) {
            let name = text(&hint, "name");
            if name.is_empty() || mac.is_empty() {
                continue;
            }
            self.devices.entry(mac).or_insert_with(|| name.clone());
            for ip in items(&hint, "ipaddrs").chain(items(&hint, "ip6addrs")) {
                if let Some(ip) = ip.as_string() {
                    self.record(ip, &name)
                }
            }
        }
    }

    pub(super) fn interfaces(&mut self, data: &JsValue) {
        for (_, dev) in properties(data) {
            if let Some(name) = self.devices.get(&text(&dev, "mac")).cloned() {
                for addr in items(&dev, "ipaddrs").chain(items(&dev, "ip6addrs")) {
                    self.record(text(&addr, "address"), &name);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn flow(n: usize) -> Flow {
        Flow {
            net: "IPV6".into(),
            protocol: "TCP".into(),
            from: Endpoint {
                ip: format!("2001:db8::{n:x}"),
                port: NonZeroU16::new(53),
            },
            to: Endpoint {
                ip: "2001:db8:1::1".into(),
                port: None,
            },
            bytes: 0,
            packets: 0,
        }
    }
    #[test]
    fn numeric_identity_survives_updates_and_separates_protocols() {
        let mut f = flow(1);
        let key = f.identity();
        assert_eq!(key, "2001:db8::1 [2001:db8::1]:53 [2001:db8:1::1] IPV6 TCP");
        f.bytes = 8192;
        f.packets = 3;
        assert_eq!(f.identity(), key);
        f.protocol = "UDP".into();
        assert_ne!(f.identity(), key);
    }

    #[test]
    fn service_protocol_and_numeric_filters_survive_renaming() {
        let mut n = Names::default();
        n.services("# comment\ndomain 53/udp\nother 53/tcp\nmy-dns 53/tcp # last\n invalid 53/tcp");
        let f = flow(1);
        n.record(f.from.ip.clone(), "Alpha");
        n.record(f.from.ip.clone(), "second");
        let row = f
            .columns(Some(&n), "tcp  2001:db8::1 Alpha:MY-DNS")
            .unwrap();
        assert_eq!(row[2], "Alpha:MY-DNS");
        assert!(f.columns(Some(&n), "alpha").is_none());
        assert_eq!(f.columns(None, "ipv6 TCP").unwrap()[2], "[2001:db8::1]:53");
    }
    #[test]
    fn a_long_lived_tab_keeps_active_names_not_all_previous_clients() {
        let mut names = Names::default();
        for i in 1..=150 {
            names.record(flow(i).from.ip, "host");
        }
        let q = names.queue(&[flow(50)]);
        assert_eq!(q, ["2001:db8:1::1"]);
        assert_eq!(names.known.len(), 1);
    }

    #[test]
    fn lookup_batches_are_ordered_bounded_and_retry_four_times() {
        let mut n = Names::default();
        let flows: Vec<_> = (1..=120).map(flow).collect();
        let mut q = n.queue(&flows);
        assert_eq!(q.len(), 100);
        assert_eq!(q[1], "2001:db8:1::1");
        assert_eq!(q.last().unwrap(), "2001:db8::63");
        n.record(q[1].clone(), "router");
        n.prune(&mut q);
        assert_eq!(q.len(), 99);
        for _ in 0..3 {
            n.miss(&q)
        }
        assert_eq!(n.queue(&flows)[0], q[0]);
        n.miss(&q);
        let next = n.queue(&flows);
        assert_eq!(next.len(), 21);
        assert_eq!(next[0], "2001:db8::64");
    }
}
