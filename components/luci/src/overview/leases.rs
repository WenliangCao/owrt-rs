//! A reservation is a session-local UCI edit, not a commit. Match a
//! current server-side lease again on POST. Never accept option names,
//! addresses or an RPC session from an arbitrary client form.

use super::{
    Call, Json, Network, Page, Session, escape, feature, fetch, field, members, rows, string,
    strings, uptime,
};
use crate::bus::object;
use crate::cgi::{Request, Status};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    V4,
    V6,
}

impl Family {
    fn list(self) -> &'static str {
        match self {
            Self::V4 => "dhcp_leases",
            Self::V6 => "dhcp6_leases",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::V4 => "macaddr",
            Self::V6 => "duid",
        }
    }
}

fn first_v6(lease: &Json) -> Option<Ipv6Addr> {
    let s = rows(lease, "ip6addrs").first()?.as_str()?;
    s.strip_suffix("/128").unwrap_or(s).parse().ok()
}

fn key(family: Family, lease: &Json) -> Option<String> {
    let id = field(lease, family.key());
    if id.is_empty() {
        return None;
    }
    Some(match family {
        Family::V4 => format!(
            "4:{id}:{}",
            field(lease, "ipaddr").parse::<Ipv4Addr>().ok()?
        ),
        Family::V6 => {
            // The first complete address determines hostid. If ip6addr
            // is absent, still bind the action to that exact address.
            let first = rows(lease, "ip6addrs").first().and_then(Json::as_str);
            let addr = first
                .map(|v| v.strip_suffix("/128").unwrap_or(v))
                .unwrap_or_else(|| field(lease, "ip6addr"));
            format!("6:{id}%{}:{addr}", field(lease, "iaid"))
        }
    })
}

fn booked(hosts: &Json, family: Family, lease: &Json) -> bool {
    let identity = field(lease, family.key());
    let key = if family == Family::V4 { "mac" } else { "duid" };
    members(hosts)
        .iter()
        .filter(|(_, item)| field(item, ".type") == "host")
        .any(|(_, item)| {
            strings(item, key).into_iter().any(|entry| {
                if entry.eq_ignore_ascii_case(identity) {
                    return true;
                }
                family == Family::V6
                    && !field(lease, "iaid").is_empty()
                    && entry.split_once('%').is_some_and(|(duid, iaid)| {
                        duid.eq_ignore_ascii_case(identity)
                            && iaid.eq_ignore_ascii_case(field(lease, "iaid"))
                    })
            })
        })
}

fn options(family: Family, lease: &Json) -> Json {
    let mut values = vec![];
    let host = field(lease, "hostname");
    if !host.is_empty() {
        values.push(("name".into(), string(host)));
    }
    if family == Family::V4 {
        values.push(("ip".into(), string(field(lease, "ipaddr"))));
    } else {
        let mut duid = field(lease, "duid").to_ascii_lowercase();
        let iaid = field(lease, "iaid");
        if !iaid.is_empty() {
            duid.push('%');
            duid.push_str(&iaid.to_ascii_lowercase());
        }
        values.push(("duid".into(), Json::Array(vec![string(duid)])));
    }
    let mac = field(lease, "macaddr");
    if !mac.is_empty() {
        values.push((
            "mac".into(),
            Json::Array(vec![string(mac.to_ascii_lowercase())]),
        ));
    }
    if family == Family::V6
        && let Some(ip) = first_v6(lease)
    {
        let words = ip.segments();
        // The installed view multiplies by 0xffff, NOT 0x10000.
        let hostid = u32::from(words[6]) * 0xffff + u32::from(words[7]);
        values.push(("hostid".into(), string(format!("{hostid:x}"))));
    }
    Json::Object(values)
}

fn can_add(bus: &mut impl Call, s: &Session) -> bool {
    s.has(bus, "uci", "dhcp", "write") && s.permits(bus, "uci", "add")
}

pub fn reserve(
    bus: &mut impl Call,
    s: &Session,
    req: &Request,
    writable: bool,
) -> Result<(), Status> {
    if !writable || req.posted("token") != Some(s.token.as_str()) || !can_add(bus, s) {
        return Err(Status::Forbidden);
    }
    let claim = req.posted("reservation").ok_or(Status::Bad)?;
    let family = match claim.as_bytes().first() {
        Some(b'4') => Family::V4,
        Some(b'6') => Family::V6,
        _ => return Err(Status::Bad),
    };
    let leases = s
        .invoke(bus, "luci-rpc", "getDHCPLeases", [])
        .map_err(Status::Ubus)?;
    let mut candidates = rows(&leases, family.list())
        .iter()
        .filter(|l| key(family, l).as_deref() == Some(claim));
    let lease = candidates.next().ok_or(Status::NotFound)?;
    if candidates.next().is_some() {
        return Err(Status::Bad);
    }
    // Two CGI processes can race after a double submission in separate
    // tabs. Lock our already-mapped immutable executable, not a path named
    // after the session or a persistent lockfile. A busy edit is not retried.
    let _guard = crate::cgi::edit_lock()?;
    let cfg = s
        .invoke(bus, "uci", "get", [("config", string("dhcp"))])
        .map_err(Status::Ubus)?;
    let hosts = cfg
        .get("values")
        .filter(|v| matches!(v, Json::Object(_)))
        .ok_or(Status::Unavailable)?;
    if booked(hosts, family, lease) {
        return Err(Status::Bad);
    }
    let reply = s
        .invoke(
            bus,
            "uci",
            "add",
            [
                ("config", string("dhcp")),
                ("type", string("host")),
                ("values", options(family, lease)),
            ],
        )
        .map_err(Status::Ubus)?;
    if field(&reply, "section").is_empty() {
        return Err(Status::Unavailable);
    }
    Ok(())
}

fn hostname(lease: &Json, hint: &Json, family: Family) -> String {
    let host = field(lease, "hostname");
    let alias = field(hint, "name");
    match (host, alias) {
        ("", "") => "-".into(),
        ("", name) if family == Family::V6 => escape(name),
        ("", _) => "-".into(),
        (name, "") => escape(name),
        (name, h) if name == h || (family == Family::V6 && field(lease, "ip6addr") == h) => {
            escape(name)
        }
        (name, h) => escape(&format!("{name} ({h})")),
    }
}

// rpcd uses false for an unlimited lease. Numeric zero means expired.
fn remaining(lease: &Json) -> Option<i64> {
    match lease.get("expires") {
        Some(Json::Bool(false)) => Some(0),
        Some(Json::Int(n)) if *n > 0 => Some(*n),
        _ => None,
    }
}

fn expiry(page: &Page<'_>, lease: &Json) -> String {
    match remaining(lease) {
        Some(0) => format!("<em>{}</em>", page.t("unlimited")),
        Some(n) => uptime(n),
        None => format!("<em>{}</em>", page.t("expired")),
    }
}

struct Leases<'a> {
    hosts: &'a Json,
    hints: &'a Json,
    vendors: &'a Json,
    features: &'a Json,
    token: Option<&'a str>,
}

impl Leases<'_> {
    fn table(&self, page: &Page<'_>, out: &mut String, family: Family, leases: &[Json]) {
        let v6 = family == Family::V6;
        let (suffix, kind, heading) = if v6 {
            ("6", "dhcpv6", "Active DHCPv6 Leases")
        } else {
            ("", "dhcpv4", "Active DHCPv4 Leases")
        };
        let iface = self
            .features
            .get("odhcpd")
            .is_some_and(|o| feature(o, kind));
        let mut columns = vec!["Hostname"];
        if iface {
            columns.insert(0, "Interface");
        }
        if v6 {
            columns.push("IPv6 addresses");
        } else {
            columns.extend(["IPv4 address", "MAC address"]);
        }
        columns.extend(["DUID", "IAID", "Remaining time"]);
        let _ = write!(
            out,
            r#"<h3>{}</h3><table id="status_leases{suffix}" class="table leases{suffix}"><tr class="tr table-titles">"#,
            page.t(heading)
        );
        for col in &columns {
            let _ = write!(
                out,
                r#"<th class="th" data-sortable-row="true">{}</th>"#,
                page.t(col)
            );
        }
        if self.token.is_some() {
            let _ = write!(
                out,
                r#"<th class="th cbi-section-actions">{}</th>"#,
                page.t("Static Lease")
            );
        }
        out.push_str("</tr>");
        if leases.is_empty() {
            let n = columns.len() + usize::from(self.token.is_some());
            let _ = write!(
                out,
                r#"<tr class="tr placeholder"><td class="td" colspan="{n}"><em>{}</em></td></tr>"#,
                page.t("No active leases found")
            );
        }
        for (i, lease) in leases.iter().enumerate() {
            let mac = field(lease, "macaddr");
            let hint = self.hints.get(mac).unwrap_or(&Json::Null);
            let mut cells = vec![hostname(lease, hint, family)];
            let display = |key| match field(lease, key) {
                "" => "-".into(),
                v if v6 => escape(&v.to_ascii_lowercase()),
                v => escape(v),
            };
            if iface {
                cells.insert(0, display("interface"));
            }
            if v6 {
                let addresses = strings(lease, "ip6addrs");
                cells.push(if addresses.is_empty() {
                    display("ip6addr")
                } else {
                    addresses
                        .iter()
                        .map(|s| escape(s))
                        .collect::<Vec<_>>()
                        .join("<br>")
                });
            } else {
                cells.push(display("ipaddr"));
                let vendor = self
                    .vendors
                    .get(&mac.to_ascii_lowercase())
                    .map(|v| field(v, "vendor"))
                    .unwrap_or_default();
                cells.push(if vendor.is_empty() {
                    escape(mac)
                } else {
                    escape(&format!("{mac} ({vendor})"))
                });
            }
            cells.extend([display("duid"), display("iaid"), expiry(page, lease)]);
            let _ = write!(
                out,
                r#"<tr class="tr cbi-rowstyle-{}" id="{kind}-{i}">"#,
                1 + i % 2
            );
            for (name, value) in columns.iter().zip(cells) {
                let marker = if *name == "Hostname" && remaining(lease).is_some() {
                    " data-lease-name"
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    r#"<td class="td" data-title="{}"{marker}>{value}</td>"#,
                    page.t(name)
                );
            }
            if let Some(token) = self.token
                && let Some(id) = key(family, lease)
            {
                let disabled = if booked(self.hosts, family, lease) {
                    " disabled"
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    r#"<td class="td cbi-section-actions" data-title="{}"><button type="button" class="cbi-button cbi-button-apply" data-reserve="{}" data-token="{}" data-tooltip="{}"{disabled}>{}</button></td>"#,
                    page.t("Static Lease"),
                    escape(&id),
                    escape(token),
                    page.t("Reserve a specific IP address for this device"),
                    page.t("Reserve IP")
                );
            }
            out.push_str("</tr>");
        }
        out.push_str("</table>");
    }
}

/// dnsmasq leases carry no interface, so fall back to the reported subnet.
fn interface(net: &Network, family: Family, lease: &Json) -> String {
    match field(lease, "interface") {
        "" if family == Family::V4 => field(lease, "ipaddr")
            .parse()
            .ok()
            .and_then(|ip| net.subnet(ip))
            .unwrap_or_default(),
        reported => net.logical(reported),
    }
    .to_owned()
}

#[derive(Default)]
struct Host {
    name: String,
    v4: String,
    v6: Vec<String>,
    interface: String,
    // Seconds left; zero never expires, None has no lease (a reservation only).
    lease: Option<i64>,
    fixed: bool,
}

fn merge(leases: &Json, hints: &Json, reservations: &Json, net: &Network) -> Vec<(String, Host)> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut all: Vec<(String, Host)> = Vec::new();
    let mut slot = |mac: &str| {
        let mac = mac.to_ascii_lowercase();
        *at.entry(mac.clone()).or_insert_with(|| {
            all.push((mac, Host::default()));
            all.len() - 1
        })
    };
    let mut found = Vec::new();
    for family in [Family::V4, Family::V6] {
        for lease in rows(leases, family.list()) {
            // A DUID-only lease has no address to match against a link.
            let mac = field(lease, "macaddr");
            if !mac.is_empty()
                && let Some(left) = remaining(lease)
            {
                found.push((slot(mac), family, lease, left));
            }
        }
    }
    let reserved: Vec<_> = members(reservations)
        .iter()
        .filter(|(_, item)| field(item, ".type") == "host")
        .flat_map(|(_, item)| strings(item, "mac").into_iter().map(move |mac| (mac, item)))
        .map(|(mac, item)| (slot(mac), item))
        .collect();
    for (index, family, lease, left) in found {
        let host = &mut all[index].1;
        if host.name.is_empty() {
            host.name = field(lease, "hostname").to_owned();
        }
        if host.interface.is_empty() {
            host.interface = interface(net, family, lease);
        }
        match family {
            Family::V4 => {
                host.v4 = field(lease, "ipaddr").to_owned();
                host.lease = Some(left);
            }
            Family::V6 => {
                let listed = strings(lease, "ip6addrs");
                let single = [field(lease, "ip6addr")];
                let addresses = if listed.is_empty() {
                    &single[..]
                } else {
                    &listed[..]
                };
                for address in addresses.iter().filter(|a| !a.is_empty()) {
                    host.v6
                        .push(address.strip_suffix("/128").unwrap_or(address).to_owned());
                }
                host.lease = host.lease.or(Some(left));
            }
        }
    }
    for (index, item) in reserved {
        let host = &mut all[index].1;
        host.fixed = true;
        if host.v4.is_empty() {
            host.v4 = field(item, "ip").to_owned();
        }
        // The administrator's own name wins over what the device announces.
        if !field(item, "name").is_empty() {
            host.name = field(item, "name").to_owned();
        }
    }
    for (mac, host) in &mut all {
        if host.name.is_empty() {
            let hint = members(hints)
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(mac))
                .map_or(&Json::Null, |(_, hint)| hint);
            host.name = field(hint, "name").to_owned();
        }
    }
    all
}

/// Leased and reserved devices by hardware address.
pub(super) fn hosts(bus: &mut impl Call, s: &Session, net: &Network) -> Json {
    let leases = fetch(bus, s, "luci-rpc", "getDHCPLeases");
    let hints = fetch(bus, s, "luci-rpc", "getHostHints");
    let reservations = super::config(bus, s, "dhcp");
    Json::Array(
        merge(&leases, &hints, &reservations, net)
            .into_iter()
            .map(|(mac, host)| {
                object([
                    ("mac", string(mac)),
                    ("name", string(host.name)),
                    ("ip", string(host.v4)),
                    (
                        "ip6",
                        Json::Array(host.v6.into_iter().map(string).collect()),
                    ),
                    ("if", string(host.interface)),
                    ("lease", host.lease.map_or(Json::Null, Json::Int)),
                    ("fixed", Json::Bool(host.fixed)),
                ])
            })
            .collect(),
    )
}

pub(super) fn render(
    page: &Page<'_>,
    bus: &mut impl Call,
    s: &Session,
    features: &Json,
    writable: bool,
    hints: &mut Option<Json>,
) -> String {
    let data = fetch(bus, s, "luci-rpc", "getDHCPLeases");
    let v4 = rows(&data, "dhcp_leases");
    let v6 = rows(&data, "dhcp6_leases");
    if v4.is_empty() && v6.is_empty() {
        return format!("<em>{}</em>", page.t("No active leases found"));
    }
    let hosts = super::config(bus, s, "dhcp");
    let hints = hints.get_or_insert_with(|| fetch(bus, s, "luci-rpc", "getHostHints"));
    let vendors = if feature(features, "ufpd") {
        fetch(bus, s, "fingerprint", "fingerprint")
    } else {
        Json::Null
    };
    let token = (writable && matches!(hosts, Json::Object(_)) && can_add(bus, s))
        .then_some(s.token.as_str());
    let model = Leases {
        hosts: &hosts,
        hints,
        vendors: &vendors,
        features,
        token,
    };
    let mut out = String::new();
    model.table(page, &mut out, Family::V4, v4);
    model.table(page, &mut out, Family::V6, v6);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn renewal_changes_the_requested_host_even_without_scalar_ip6addr() {
        let old = parse(r#"{"duid":"a1","ip6addrs":["2001:db8::1/128"]}"#).unwrap();
        let new = parse(r#"{"duid":"a1","ip6addrs":["2001:db8::2/128"]}"#).unwrap();
        assert_ne!(key(Family::V6, &old), key(Family::V6, &new));
    }

    #[test]
    fn one_device_joins_its_families_hints_and_reservation() {
        let leases = parse(
            r#"{"dhcp_leases":[{"expires":60,"macaddr":"AA:BB","hostname":"laptop","ipaddr":"192.0.2.5"},{"expires":60,"macaddr":"CC:DD","ipaddr":"192.0.2.6"}],
            "dhcp6_leases":[{"expires":60,"macaddr":"aa:bb","ip6addrs":["2001:db8::5/128"]},{"expires":false,"duid":"00:01","ip6addr":"2001:db8::6"}]}"#,
        )
        .unwrap();
        let hints = parse(r#"{"CC:DD":{"name":"printer"},"AA:BB":{"name":"unused"}}"#).unwrap();
        let reserved = parse(
            r#"{"a":{".type":"host","name":"nas","mac":["EE:FF"],"ip":"192.0.2.9"},"b":{".type":"host","mac":"aa:bb"},"c":{".type":"dnsmasq","mac":"00:01"}}"#,
        )
        .unwrap();
        let all = merge(&leases, &hints, &reserved, &Network::reported(Json::Null));
        let view: Vec<_> = all
            .iter()
            .map(|(mac, h)| {
                (
                    mac.as_str(),
                    h.name.as_str(),
                    h.v4.as_str(),
                    h.v6.len(),
                    h.lease,
                    h.fixed,
                )
            })
            .collect();
        assert_eq!(
            view,
            [
                ("aa:bb", "laptop", "192.0.2.5", 1, Some(60), true),
                ("cc:dd", "printer", "192.0.2.6", 0, Some(60), false),
                ("ee:ff", "nas", "192.0.2.9", 0, None, true),
            ]
        );
    }

    #[test]
    fn clients_join_the_logical_interface_by_device_or_unambiguous_subnet() {
        let net = Network::reported(
            parse(
                r#"{"interface":[
              {"interface":"lan","l3_device":"br-lan","ipv4-address":[{"address":"192.0.2.1","mask":24}]},
              {"interface":"iot","l3_device":"br-iot","ipv4-address":[{"address":"192.0.2.129","mask":25}]},
              {"interface":"a","l3_device":"br-x","ipv4-address":[{"address":"198.51.100.1","mask":24}]},
              {"interface":"b","l3_device":"br-x","ipv4-address":[{"address":"198.51.100.2","mask":24}]},
              {"interface":"wan","l3_device":"wan","ipv4-address":[{"address":"203.0.113.9","mask":0}]},
              {"interface":"off","up":false}]}"#,
            )
            .unwrap(),
        );
        let data = parse(
            r#"{"dhcp_leases":[
              {"expires":60,"macaddr":"00:01","ipaddr":"192.0.2.5"},
              {"expires":60,"macaddr":"00:02","ipaddr":"192.0.2.200"},
              {"expires":60,"macaddr":"00:03","ipaddr":"198.51.100.7"},
              {"expires":60,"macaddr":"00:04","ipaddr":"10.0.0.7"},
              {"expires":60,"macaddr":"00:05","ipaddr":"10.0.0.8"},
              {"expires":60,"macaddr":"00:06","ipaddr":"10.0.0.9","interface":"iot"}],
            "dhcp6_leases":[
              {"expires":60,"macaddr":"00:01","interface":"br-iot","ip6addr":"2001:db8::1"},
              {"expires":60,"macaddr":"00:04","interface":"br-lan","ip6addr":"2001:db8::4"},
              {"expires":60,"macaddr":"00:07","interface":"br-lan","ip6addr":"2001:db8::7"},
              {"expires":60,"macaddr":"00:08","interface":"br-x","ip6addr":"2001:db8::8"},
              {"expires":60,"macaddr":"00:09","ip6addr":"2001:db8::9"}]}"#,
        )
        .unwrap();
        let all = merge(&data, &Json::Null, &Json::Null, &net);
        let placed: Vec<_> = all
            .iter()
            .map(|(mac, host)| (mac.as_str(), host.interface.as_str()))
            .collect();
        assert_eq!(
            placed,
            [
                ("00:01", "lan"),
                ("00:02", "iot"),
                ("00:03", ""),
                ("00:04", "lan"),
                ("00:05", ""),
                ("00:06", "iot"),
                ("00:07", "lan"),
                ("00:08", "br-x"),
                ("00:09", ""),
            ]
        );
    }

    #[test]
    fn expired_or_malformed_leases_cannot_hide_a_live_renewal() {
        let data = parse(
            r#"{
          "dhcp_leases":[
            {"expires":0,"macaddr":"AA:BB","ipaddr":"192.0.2.5"},
            {"expires":-1,"macaddr":"cc:dd"},
            {"macaddr":"ee:ff"},
            {"expires":true,"macaddr":"00:01"},
            {"expires":"60","macaddr":"00:02"},
            {"expires":1,"macaddr":"aa:bb","ipaddr":"192.0.2.9"}],
          "dhcp6_leases":[
            {"expires":0,"duid":"a1"},
            {"expires":false,"macaddr":"00:03","duid":"b2","ip6addr":"2001:db8::1"}]}
        "#,
        )
        .unwrap();
        let all = merge(
            &data,
            &Json::Null,
            &Json::Null,
            &Network::reported(Json::Null),
        );
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].1.v4, "192.0.2.9");
        assert_eq!(all[1].1.v6, ["2001:db8::1"]);
    }

    #[test]
    fn duid_iaid_and_legacy_hostid_are_not_interchangeable() {
        let lease =
            parse(r#"{"ip6addrs":["2001:db8::1:2/128"],"duid":"AA","iaid":"B","macaddr":"01:AB"}"#)
                .unwrap();
        let cfg = parse(r#"{"one":{".type":"host","duid":["aa%a"]}}"#).unwrap();
        assert!(!booked(&cfg, Family::V6, &lease));
        let cfg = parse(r#"{"one":{".type":"host","duid":"aa%B"}}"#).unwrap();
        assert!(booked(&cfg, Family::V6, &lease));
        let values = options(Family::V6, &lease);
        assert_eq!(field(&values, "hostid"), "10001");
        assert_eq!(strings(&values, "duid"), ["aa%b"]);
        assert_eq!(strings(&values, "mac"), ["01:ab"]);
    }
}
