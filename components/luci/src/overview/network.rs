//! WANs are selected by default routes in the main table, not by UCI names.
//! Use the same network snapshot for link statistics, badges and upstreams.

use super::{
    Call, Json, Page, Session, config, escape, fetch, field, item, members, num, rows, string,
    strings, table, uptime,
};
use std::cmp::Ordering;
use std::fmt::Write as _;
use std::net::Ipv4Addr;

pub(crate) struct Snapshot {
    pub config: Json,
    devices: Json,
    interfaces: Json,
}

impl Snapshot {
    // The boot service needs only the default routes and link metadata.
    // Session-specific UCI configuration is never part of the sampler.
    pub(super) fn for_history(bus: &mut impl Call) -> Option<Self> {
        Some(Self {
            config: Json::Null,
            interfaces: bus
                .call("network.interface", "dump", crate::bus::object([]))
                .ok()?,
            devices: bus
                .call("luci-rpc", "getNetworkDevices", crate::bus::object([]))
                .ok()?,
        })
    }

    pub fn read(bus: &mut impl Call, s: &Session) -> Self {
        Self {
            config: config(bus, s, "network"),
            ..Self::links(bus, s)
        }
    }

    // A binding selector needs interface and link status, not WAN credentials.
    pub fn links(bus: &mut impl Call, s: &Session) -> Self {
        Self::devices_only(bus, s).with_interfaces(bus, s)
    }
    pub fn with_interfaces(mut self, bus: &mut impl Call, s: &Session) -> Self {
        self.interfaces = fetch(bus, s, "network.interface", "dump");
        self
    }
    #[cfg(test)]
    pub(super) fn reported(interfaces: Json) -> Self {
        Self {
            config: Json::Null,
            devices: Json::Null,
            interfaces,
        }
    }
    pub fn devices_only(bus: &mut impl Call, s: &Session) -> Self {
        Self {
            config: Json::Null,
            devices: fetch(bus, s, "luci-rpc", "getNetworkDevices"),
            interfaces: Json::Null,
        }
    }

    pub fn bindings(&self) -> impl Iterator<Item = (&str, &str)> {
        self.interfaces().filter(|(name, _)| *name != "loopback")
    }

    pub(crate) fn states(&self) -> impl Iterator<Item = (&str, &Json)> {
        rows(&self.interfaces, "interface")
            .iter()
            .filter_map(|row| {
                let name = field(row, "interface");
                (!name.is_empty()).then_some((name, row))
            })
    }

    pub fn interfaces(&self) -> impl Iterator<Item = (&str, &str)> {
        self.states()
            .map(|(name, row)| (name, field(row, "l3_device")))
    }

    pub fn interface_up(&self, name: &str) -> bool {
        rows(&self.interfaces, "interface").iter().any(|row| {
            field(row, "interface") == name && matches!(row.get("up"), Some(Json::Bool(true)))
        })
    }

    pub(crate) fn first_ipv4(&self, name: &str) -> Option<(&str, u8)> {
        let iface = rows(&self.interfaces, "interface")
            .iter()
            .find(|r| field(r, "interface") == name)?;
        let entry = rows(iface, "ipv4-address").first()?;
        let Some(Json::Int(prefix)) = entry.get("mask") else {
            return None;
        };
        Some((field(entry, "address"), u8::try_from(*prefix).ok()?))
    }

    /// The logical interface behind a lease's reported name. odhcpd reports the
    /// kernel device; several interfaces on one device stay ambiguous.
    pub(super) fn logical<'a>(&'a self, reported: &'a str) -> &'a str {
        // A down interface has no device; it must not claim a nameless lease.
        if reported.is_empty() || self.interfaces().any(|(name, _)| name == reported) {
            return reported;
        }
        let mut owners = self.interfaces().filter(|(_, dev)| *dev == reported);
        match (owners.next(), owners.next()) {
            (Some((name, _)), None) => name,
            _ => reported,
        }
    }

    /// The interface whose reported IPv4 subnet most specifically contains an
    /// address. Two interfaces with an equally specific match give no answer.
    pub(super) fn subnet(&self, address: Ipv4Addr) -> Option<&str> {
        let mut best: Option<(u32, Option<&str>)> = None;
        for (name, state) in self.states() {
            for entry in rows(state, "ipv4-address") {
                let Some(prefix) = num(entry, "mask")
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| (1..=32).contains(n))
                else {
                    continue;
                };
                let Ok(local) = field(entry, "address").parse::<Ipv4Addr>() else {
                    continue;
                };
                if (u32::from(local) ^ u32::from(address)) >> (32 - prefix) != 0 {
                    continue;
                }
                best = match best {
                    Some((n, _)) if n > prefix => best,
                    Some((n, owner)) if n == prefix && owner != Some(name) => Some((n, None)),
                    _ => Some((prefix, Some(name))),
                };
            }
        }
        best?.1
    }

    pub(crate) fn device_names(&self) -> impl Iterator<Item = &str> {
        members(&self.devices).iter().map(|(name, _)| name.as_str())
    }

    pub fn physical_names(&self) -> impl Iterator<Item = &str> {
        self.device_names()
            .filter(|name| !name.starts_with('@') && !matches!(self.device(name), Json::Null))
    }

    pub fn device(&self, name: &str) -> &Json {
        if name == "lo"
            || [
                "wmaster", "wifi", "hwsim", "imq", "ifb", "mon.wlan", "sit", "gre", "gretap",
                "ip6gre", "ip6tnl", "tunl",
            ]
            .iter()
            .any(|prefix| {
                name.strip_prefix(prefix)
                    .and_then(|s| s.as_bytes().first())
                    .is_some_and(u8::is_ascii_digit)
            })
        {
            return &Json::Null;
        }
        self.devices.get(name).unwrap_or(&Json::Null)
    }

    fn kind(&self, name: &str) -> (&'static str, &'static str) {
        let dev = self.device(name);
        match field(dev, "devtype") {
            _ if name.starts_with('@') => ("alias", "Alias Interface"),
            "wlan" => ("wifi", "Wireless Adapter"),
            "bridge" => ("bridge", "Bridge"),
            "wireguard" => ("wireguard", "WireGuard Interface"),
            "tunnel" => ("tunnel", "Tunnel Interface"),
            "vlan" => ("vlan", "Software VLAN"),
            _ if name.contains('.') => ("vlan", "Software VLAN"),
            "dsa" => ("switch", "Switch port"),
            _ => {
                let opt = members(&self.config)
                    .iter()
                    .find(|(_, j)| field(j, ".type") == "device" && field(j, "name") == name);
                match opt.map(|(_, j)| field(j, "type")) {
                    Some("bridge") => ("bridge", "Bridge"),
                    Some("8021ad" | "8021q") => ("vlan", "Software VLAN"),
                    Some("vrf") => ("vrf", "Virtual Routing and Forwarding (VRF)"),
                    _ => ("ethernet", "Ethernet Adapter"),
                }
            }
        }
    }

    pub fn badge(&self, page: &Page<'_>, name: &str, mark_down: bool) -> (String, String) {
        let (kind, desc) = self.kind(name);
        let up = self
            .device(name)
            .get("flags")
            .and_then(|d| d.get("up"))
            .map_or(kind == "alias", |v| matches!(v, Json::Bool(true)));
        let suffix = if mark_down && !up || name.is_empty() {
            "_disabled"
        } else {
            ""
        };
        (
            format!("{kind}{suffix}"),
            format!("{}: &quot;{}&quot;", page.t(desc), escape(name)),
        )
    }
}

/// Numeric runs are compared as arbitrary-length integers; a long interface
/// suffix cannot wrap into an unrelated sort key.
pub(crate) fn natural(mut a: &str, mut b: &str) -> Ordering {
    while !a.is_empty() && !b.is_empty() {
        let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
        let (na, nb) = (digits(a), digits(b));
        let order = if na > 0 && nb > 0 {
            let x = a[..na].trim_start_matches('0');
            let y = b[..nb].trim_start_matches('0');
            a = &a[na..];
            b = &b[nb..];
            x.len().cmp(&y.len()).then_with(|| x.cmp(y))
        } else {
            let mut x = a.chars();
            let mut y = b.chars();
            let order = x.next().cmp(&y.next());
            a = x.as_str();
            b = y.as_str();
            order
        };
        if !order.is_eq() {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

pub(super) fn read(bus: &mut impl Call, s: &Session, path: &str) -> Option<String> {
    let response = s
        .invoke(bus, "file", "read", [("path", string(path))])
        .ok()?;
    Some(response.get("data")?.as_str()?.to_owned())
}

fn expiry(iface: &Json) -> Option<i64> {
    let elapsed = num(iface, "uptime")?.max(0);
    let data = iface.get("data")?;
    if let Some(lease) = num(data, "leasetime") {
        return Some(if lease > 0 {
            lease - elapsed % lease
        } else {
            0
        });
    }
    let first = rows(iface, "ipv6-prefix")
        .iter()
        .chain(rows(iface, "ipv6-address"))
        .next()?;
    Some(num(first, "valid")?.max(0))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    V4,
    V6,
}

impl Family {
    fn target(self) -> &'static str {
        match self {
            Self::V4 => "0.0.0.0",
            Self::V6 => "::",
        }
    }

    fn routes(self, iface: &Json) -> impl Iterator<Item = &Json> {
        rows(iface, "route").iter().filter(move |route| {
            field(route, "target") == self.target() && num(route, "mask") == Some(0)
        })
    }

    fn is_uplink(self, iface: &Json) -> bool {
        self.routes(iface).any(|route| {
            matches!(
                route.get("table"),
                None | Some(Json::Null | Json::Int(0) | Json::Bool(false))
            )
        })
    }

    fn uplinks(self, interfaces: &Json) -> Vec<&Json> {
        let mut result = rows(interfaces, "interface")
            .iter()
            .filter(|n| self.is_uplink(n))
            .collect::<Vec<_>>();
        result.sort_by(|a, b| {
            num(a, "metric")
                .cmp(&num(b, "metric"))
                .then_with(|| natural(field(a, "interface"), field(b, "interface")))
        });
        result.dedup_by_key(|iface| field(iface, "interface"));
        result
    }

    fn addresses(self, iface: &Json) -> Vec<String> {
        if self == Self::V4 {
            return rows(iface, "ipv4-address").iter().map(cidr).collect();
        }
        let mut addrs = vec![];
        for entry in rows(iface, "ipv6-address").iter().chain(
            rows(iface, "ipv6-prefix-assignment")
                .iter()
                .filter_map(|a| a.get("local-address")),
        ) {
            let v = cidr(entry);
            if !addrs.contains(&v) {
                addrs.push(v);
            }
        }
        addrs
    }

    fn upstream(
        self,
        page: &Page<'_>,
        net: &Snapshot,
        iface: &Json,
        stats: &Json,
        out: &mut String,
    ) {
        let device = field(iface, "l3_device");
        let proto = field(iface, "proto");
        let active = if device.is_empty() || proto == "none" {
            ""
        } else {
            "active"
        };
        let v6 = self == Self::V6;
        let title = page.t(if v6 { "IPv6 Upstream" } else { "IPv4 Upstream" });
        let _ = write!(
            out,
            r#"<div class="ifacebox"><div class="ifacebox-head center {active}"><strong>{title}</strong></div><div class="ifacebox-body left"><span>"#
        );
        let mut add = |label: &str, text: &str| {
            item(out, &page.t(label), text);
            out.push_str("<br>");
        };
        let label = match proto {
            "none" => "Unmanaged",
            "static" => "Static address",
            "dhcp" => "DHCP client",
            "dhcpv6" => "DHCPv6 client",
            "pppoe" => "PPPoE",
            "ppp" => "PPP",
            "" => "Unknown",
            _ => proto,
        };
        add("Protocol", &page.t(label));
        if v6 {
            for p in rows(iface, "ipv6-prefix") {
                add("Prefix Delegated", &cidr(p));
            }
        }
        for addr in self.addresses(iface) {
            add("Address", &addr);
        }
        let gateway = self
            .routes(iface)
            .next()
            .map(|r| field(r, "nexthop"))
            .filter(|s| !s.is_empty())
            .unwrap_or(self.target());
        add("Gateway", &escape(gateway));
        for dns in strings(iface, "dns-server")
            .into_iter()
            .filter(|s| s.contains(':') == v6)
        {
            add("DNS", &escape(dns));
        }
        if let Some(seconds) = expiry(iface) {
            add("Expires", &uptime(seconds));
        }
        if let Some(seconds) = num(iface, "uptime").filter(|n| *n > 0) {
            add("Connected", &uptime(seconds));
        }
        if v6
            && proto == "dhcpv6"
            && let Some(values) = stats.get(device)
        {
            let mut body = String::from(
                r#"<span class="cbi-tooltip-container">📊<span class="cbi-tooltip"><span>"#,
            );
            for (i, (name, n)) in members(values).iter().enumerate() {
                if i > 0 {
                    body.push_str("<br>");
                }
                let label = escape(name).replacen("dhcp_", &format!("{} ", page.t("DHCPv6")), 1);
                if let Json::Int(n) = n {
                    item(&mut body, &label, &format!("{n} {}", page.t("pkts")));
                }
            }
            body.push_str("</span></span></span>");
            item(out, &page.t("DHCPv6 Statistics"), &body);
        }
        let (icon, description) = net.badge(page, device, false);
        let _ = write!(
            out,
            r#"</span><div><span class="ifacebadge"><img src="/luci-static/resources/icons/{icon}.svg" title=""><span>"#
        );
        item(
            out,
            &page.t("Device"),
            if device.is_empty() { "-" } else { &description },
        );
        out.push_str("<br>");
        let mac = field(net.device(device), "mac");
        if !mac.is_empty() {
            item(
                out,
                &page.t("MAC address"),
                &escape(&mac.to_ascii_uppercase()),
            );
        }
        out.push_str("</span></span></div></div></div>");
    }
}

fn cidr(a: &Json) -> String {
    format!(
        "{}/{}",
        escape(field(a, "address")),
        num(a, "mask").unwrap_or(0)
    )
}

pub(super) fn render(page: &Page<'_>, bus: &mut impl Call, s: &Session, net: &Snapshot) -> String {
    let mut out = String::from(r#"<div class="network-status-table">"#);
    let stats = fetch(bus, s, "luci", "getOdhcp6cStats");
    for family in [Family::V4, Family::V6] {
        for iface in family.uplinks(&net.interfaces) {
            family.upstream(
                page,
                net,
                iface,
                stats.get("result").unwrap_or(&Json::Null),
                &mut out,
            );
        }
    }
    out.push_str("</div>");
    let mut counter = |name: &str| {
        read(
            bus,
            s,
            &format!("/proc/sys/net/netfilter/nf_conntrack_{name}"),
        )
        .and_then(|t| t.trim().parse::<u64>().ok())
    };
    let connections = match (counter("count"), counter("max")) {
        (Some(n), Some(max)) if max > 0 => {
            let pc = (100. / max as f64 * n as f64).floor() as u64;
            format!(
                r#"<div class="cbi-progressbar" title="{n} / {max} ({pc}%)"><div style="width:{pc}.00%"></div></div>"#
            )
        }
        _ => "?".into(),
    };
    out.push_str(&table(page, &[("Active Connections", connections)]));
    out
}

pub(crate) fn uplink_families(iface: &Json) -> Option<&'static str> {
    match (Family::V4.is_uplink(iface), Family::V6.is_uplink(iface)) {
        (true, true) => Some("IPv4 / IPv6"),
        (true, false) => Some("IPv4"),
        (false, true) => Some("IPv6"),
        (false, false) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn main_table_multipath_metric_then_numeric_interface() {
        let snapshot=parse(r#"{"interface":[
        {"interface":"wan","metric":1,"route":[{"target":"0.0.0.0","mask":0,"table":11}]},
        {"interface":"uplink10","metric":3,"route":[{"target":"0.0.0.0","mask":0}]},
        {"interface":"uplink2","metric":3,"route":[{"target":"0.0.0.0","mask":0},{"target":"0.0.0.0","mask":0}]},
        {"interface":"isp","metric":2,"route":[{"target":"0.0.0.0","mask":0},{"target":"::","mask":0}]}
        ]}"#).unwrap();
        let names = |f: Family| {
            f.uplinks(&snapshot)
                .iter()
                .map(|i| field(i, "interface"))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(Family::V4), ["isp", "uplink2", "uplink10"]);
        assert_eq!(names(Family::V6), ["isp"]);
        assert_eq!(
            rows(&snapshot, "interface")
                .iter()
                .map(uplink_families)
                .collect::<Vec<_>>(),
            [None, Some("IPv4"), Some("IPv4"), Some("IPv4 / IPv6")]
        );
    }
    #[test]
    fn expiry_counts_full_lease_on_boundary_and_first_v6_lifetime() {
        for (inputs, seconds) in [
            (r#"{"uptime":3600,"data":{"leasetime":1800}}"#, 1800),
            (r#"{"uptime":0,"data":{"leasetime":0}}"#, 0),
            (
                r#"{"uptime":1,"data":{},"ipv6-prefix":[{"valid":27}],"ipv6-address":[{"valid":30}]}"#,
                27,
            ),
        ] {
            assert_eq!(expiry(&parse(inputs).unwrap()), Some(seconds));
        }
    }
}
