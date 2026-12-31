//! Session-scoped dashboard data projected from the existing status readers.
mod render;
pub(crate) use render::render;

use super::{
    Call, Json, Network, Session, feature, fetch, field, members, network, num, ports, rows,
    string, strings,
};
use crate::bus::object;
use crate::menu::Node;
use crate::system::check::wireless::mac;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read as _;
use std::net::Ipv4Addr;

const MAX_PORTS: usize = 32;
const MAX_CLIENTS: usize = 256;
const MAX_RADIOS: usize = 16;

fn hardware_ports(known: &[String]) -> impl Iterator<Item = &String> {
    known
        .iter()
        .filter(|port| port.as_str() != "lo")
        .take(MAX_PORTS)
}

fn integer(value: Option<i64>) -> Json {
    value
        .filter(|value| *value >= 0)
        .map_or(Json::Null, Json::Int)
}

fn sample(path: &str, limit: u64) -> Option<String> {
    let mut data = String::new();
    File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_string(&mut data)
        .ok()?;
    ((data.len() as u64) <= limit).then_some(data)
}

fn processor(stat: &str) -> Option<Json> {
    let mut lines = stat.lines();
    let mut fields = lines.next()?.split_ascii_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let ticks: Vec<u64> = fields
        .take(8)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let idle = ticks
        .get(3)?
        .checked_add(ticks.get(4).copied().unwrap_or_default())?;
    let total = ticks
        .iter()
        .try_fold(0u64, |sum, value| sum.checked_add(*value))?;
    let cores = lines
        .take_while(|line| {
            line.strip_prefix("cpu")
                .and_then(|part| part.as_bytes().first())
                .is_some_and(u8::is_ascii_digit)
        })
        .count();
    Some(object([
        ("busy", string(total.checked_sub(idle)?.to_string())),
        ("total", string(total.to_string())),
        ("cores", Json::Int(cores as i64)),
    ]))
}

fn temperature() -> Option<i64> {
    let path = "/sys/class/thermal/thermal_zone0/";
    let kind = sample(&format!("{path}type"), 128)?;
    if !kind.trim().starts_with("cpu") {
        return None;
    }
    sample(&format!("{path}temp"), 64)?.trim().parse().ok()
}

fn counters(stats: &Json) -> [Json; 2] {
    ["rx_bytes", "tx_bytes"].map(|name| {
        num(stats, name)
            .filter(|v| *v >= 0)
            .map_or(Json::Null, |v| string(v.to_string()))
    })
}

fn devices(net: &Network, known: &[String]) -> Json {
    Json::Object(
        hardware_ports(known)
            .map(|name| {
                let device = net.device(name);
                let link = device.get("link").unwrap_or(&Json::Null);
                let [rx, tx] = counters(device.get("stats").unwrap_or(&Json::Null));
                (
                    name.clone(),
                    object([
                        (
                            "carrier",
                            link.get("carrier")
                                .filter(|value| matches!(value, Json::Bool(_)))
                                .cloned()
                                .unwrap_or(Json::Null),
                        ),
                        (
                            "speed",
                            integer(num(link, "speed").filter(|value| *value > 0)),
                        ),
                        (
                            "duplex",
                            string(match field(link, "duplex") {
                                "full" => "full",
                                "half" => "half",
                                _ => "",
                            }),
                        ),
                        ("rx", rx),
                        ("tx", tx),
                    ]),
                )
            })
            .collect(),
    )
}

fn read_live(bus: &mut impl Call, session: &Session, net: &Network, known: &[String]) -> Json {
    let info = fetch(bus, session, "system", "info");
    let memory = info.get("memory").unwrap_or(&Json::Null);
    let mut sample_time = Json::Null;
    let mut cpu = Json::Null;
    let mut temp = None;
    if matches!(info, Json::Object(_)) {
        sample_time = sample("/proc/uptime", 128)
            .and_then(|raw| raw.split_ascii_whitespace().next()?.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.)
            .map_or(Json::Null, Json::Float);
        cpu = sample("/proc/stat", 16 * 1024)
            .and_then(|stat| processor(&stat))
            .unwrap_or(Json::Null);
        temp = temperature();
    }
    let conn = network::read(bus, session, "/proc/sys/net/netfilter/nf_conntrack_count")
        .and_then(|value| value.trim().parse().ok());
    let max = network::read(bus, session, "/proc/sys/net/netfilter/nf_conntrack_max")
        .and_then(|value| value.trim().parse().ok());
    let traffic = net
        .dashboard_uplinks()
        .into_iter()
        .find_map(|(interface, _)| {
            let name = field(interface, "l3_device");
            if matches!(name, "" | "lo") {
                return None;
            }
            let device = net.device(name);
            let [rx, tx] = counters(device.get("stats")?);
            if rx == Json::Null || tx == Json::Null {
                return None;
            }
            let mac = field(device, "mac");
            Some(object([
                ("device", string(name)),
                ("mac", string(mac)),
                ("ifindex", integer(num(device, "ifindex"))),
                ("rx", rx),
                ("tx", tx),
            ]))
        });
    object([
        ("at", sample_time),
        ("cpu", cpu),
        ("temp", temp.map_or(Json::Null, Json::Int)),
        ("uptime", integer(num(&info, "uptime"))),
        (
            "load",
            Json::Array(rows(&info, "load").iter().take(3).cloned().collect()),
        ),
        (
            "memory",
            object([
                ("total", integer(num(memory, "total"))),
                (
                    "available",
                    integer(num(memory, "available").or_else(|| num(memory, "free"))),
                ),
                ("buffered", integer(num(memory, "buffered"))),
                ("cached", integer(num(memory, "cached"))),
            ]),
        ),
        ("conn", integer(conn)),
        ("conn_max", integer(max)),
        ("traffic", traffic.unwrap_or(Json::Null)),
        ("ports", devices(net, known)),
    ])
}

fn address(interface: &Json, key: &str) -> String {
    rows(interface, key)
        .iter()
        .find_map(|entry| {
            let ip: std::net::IpAddr = field(entry, "address").parse().ok()?;
            let prefix = num(entry, "mask")
                .filter(|value| (0..=if ip.is_ipv4() { 32 } else { 128 }).contains(value))?;
            Some(format!("{ip}/{prefix}"))
        })
        .unwrap_or_default()
}

fn local_network(interface: &Json, name: &str) -> bool {
    name == "lan"
        || field(interface, "device") == "br-lan"
        || field(interface, "l3_device") == "br-lan"
}

fn parse_arp<'a>(raw: &'a str, lan: &BTreeSet<&str>) -> impl Iterator<Item = (&'a str, Ipv4Addr)> {
    raw.lines().skip(1).filter_map(|line| {
        let mut parts = line.split_ascii_whitespace();
        let ip = parts.next()?.parse().ok()?;
        let _ = parts.next()?;
        let flags = u32::from_str_radix(parts.next()?.strip_prefix("0x")?, 16).ok()?;
        let hardware = parts.next()?;
        let _ = parts.next()?;
        let device = parts.next()?;
        (flags & 2 != 0 && mac(hardware) && lan.contains(device)).then_some((hardware, ip))
    })
}

#[derive(Default)]
struct Client {
    name: String,
    ip: String,
    source: &'static str,
    online: bool,
}

fn station_macs(bus: &mut impl Call, session: &Session) -> BTreeSet<String> {
    let mut stations = BTreeSet::new();
    if !session.permits(bus, "iwinfo", "assoclist") {
        return stations;
    }
    let radios = fetch(bus, session, "luci-rpc", "getWirelessDevices");
    let mut names = BTreeSet::new();
    for (_, radio) in members(&radios)
        .iter()
        .filter(|(_, radio)| feature(radio, "up"))
    {
        for net in rows(radio, "interfaces") {
            let dev = field(net, "ifname");
            if !dev.is_empty()
                && dev.len() <= 15
                && dev
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                names.insert(dev);
            }
        }
    }
    for dev in names.into_iter().take(MAX_RADIOS) {
        if let Ok(list) = session.invoke(bus, "iwinfo", "assoclist", [("device", string(dev))]) {
            for address in rows(&list, "results")
                .iter()
                .map(|row| field(row, "mac"))
                .filter(|address| mac(address))
            {
                stations.insert(address.to_ascii_uppercase());
                if stations.len() >= MAX_CLIENTS {
                    return stations;
                }
            }
        }
    }
    stations
}

fn combine_clients(
    leases: &Json,
    hints: &Json,
    stations: &BTreeSet<String>,
    arp: &str,
    lan: &BTreeSet<&str>,
) -> Json {
    let mut clients = BTreeMap::<String, Client>::new();
    for address in stations {
        clients.insert(
            address.clone(),
            Client {
                source: "wifi",
                online: true,
                ..Default::default()
            },
        );
    }
    for (address, ip) in parse_arp(arp, lan).take(MAX_CLIENTS) {
        let row = clients.entry(address.to_ascii_uppercase()).or_default();
        if !row.online {
            row.source = "neighbor";
            row.online = true;
        }
        row.ip = ip.to_string();
    }
    for lease in rows(leases, "dhcp_leases").iter().take(MAX_CLIENTS) {
        let address = field(lease, "macaddr");
        if !mac(address) {
            continue;
        }
        let row = clients.entry(address.to_ascii_uppercase()).or_default();
        if row.source.is_empty() {
            row.source = "lease";
        }
        row.name = field(lease, "hostname").into();
        if row.ip.is_empty()
            && let Ok(ip) = field(lease, "ipaddr").parse::<Ipv4Addr>()
        {
            row.ip = ip.to_string();
        }
    }
    for (address, hint) in members(hints) {
        if let Some(row) = clients.get_mut(&address.to_ascii_uppercase()) {
            if row.name.is_empty() {
                row.name = field(hint, "name").into();
            }
            if row.ip.is_empty() {
                row.ip = ["ipaddrs", "ip6addrs"]
                    .into_iter()
                    .flat_map(|key| strings(hint, key))
                    .find_map(|ip| ip.parse::<std::net::IpAddr>().ok())
                    .map_or_else(String::new, |ip| ip.to_string());
            }
        }
    }
    let mut clients: Vec<_> = clients.into_iter().collect();
    clients.sort_by(|(left_id, left), (right_id, right)| {
        (!left.online, &left.name, left_id).cmp(&(!right.online, &right.name, right_id))
    });
    Json::Array(
        clients
            .into_iter()
            .take(MAX_CLIENTS)
            .map(|(address, row)| {
                object([
                    (
                        "name",
                        string(row.name.chars().take(128).collect::<String>()),
                    ),
                    ("ip", string(row.ip)),
                    ("mac", string(address)),
                    ("source", string(row.source)),
                    ("online", Json::Bool(row.online)),
                ])
            })
            .collect(),
    )
}

fn read_links(
    bus: &mut impl Call,
    session: &Session,
    net: &Network,
    known: &[String],
    menu: &Node,
) -> Json {
    let hints = fetch(bus, session, "luci-rpc", "getHostHints");
    let arp = if matches!(hints, Json::Object(_)) {
        sample("/proc/net/arp", 128 * 1024)
    } else {
        None
    };
    let leases = fetch(bus, session, "luci-rpc", "getDHCPLeases");
    let lan = net
        .states()
        .filter(|(name, interface)| local_network(interface, name))
        .map(|(_, interface)| field(interface, "l3_device"))
        .filter(|name| !name.is_empty())
        .collect();
    let stations = station_macs(bus, session);
    let clients = combine_clients(
        &leases,
        &hints,
        &stations,
        arp.as_deref().unwrap_or_default(),
        &lan,
    );
    let mut names = BTreeSet::new();
    let mut uplinks = Vec::new();
    for (interface, route) in net.dashboard_uplinks() {
        let name = field(interface, "interface");
        if names.insert(name) && uplinks.len() < MAX_PORTS {
            uplinks.push(object([
                ("name", string(name)),
                ("device", string(field(interface, "l3_device"))),
                ("proto", string(field(interface, "proto"))),
                ("ip4", string(address(interface, "ipv4-address"))),
                ("ip6", string(address(interface, "ipv6-address"))),
                ("prefix", string(address(interface, "ipv6-prefix"))),
                ("gateway", string(field(route, "nexthop"))),
                (
                    "dns",
                    Json::Array(
                        strings(interface, "dns-server")
                            .into_iter()
                            .take(8)
                            .map(string)
                            .collect(),
                    ),
                ),
                ("uptime", integer(num(interface, "uptime"))),
            ]));
        }
    }
    let lan = net
        .states()
        .find(|(name, interface)| local_network(interface, name))
        .map_or_else(String::new, |(_, interface)| {
            address(interface, "ipv4-address")
        });
    let map = ports::topology::map(&net.config, &Json::Null);
    let ports = Json::Array(
        hardware_ports(known)
            .map(|name| {
                let networks = map
                    .get(name.as_str())
                    .map(|entry| {
                        entry
                            .networks
                            .iter()
                            .map(|(iface, _, _)| string(*iface))
                            .collect()
                    })
                    .unwrap_or_default();
                object([("name", string(name)), ("networks", Json::Array(networks))])
            })
            .collect(),
    );
    let permits = |path| menu.resolve(path, true).is_some_and(|route| route.allowed);
    object([
        ("uplinks", Json::Array(uplinks)),
        ("lan", string(lan)),
        ("ports", ports),
        ("clients", clients),
        (
            "visible_clients",
            Json::Bool(arp.is_some() || !stations.is_empty() || matches!(leases, Json::Object(_))),
        ),
        ("interfaces", Json::Bool(permits("admin/network/network"))),
    ])
}

pub(crate) fn live(bus: &mut impl Call, session: &Session) -> Json {
    let net = Network::links(bus, session);
    let known = ports::known(bus, session);
    read_live(bus, session, &net, &known)
}

pub(crate) fn links(bus: &mut impl Call, session: &Session, menu: &Node) -> Json {
    let net = Network::read(bus, session);
    let known = ports::known(bus, session);
    read_links(bus, session, &net, &known, menu)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;

    #[test]
    fn cpu_ignores_guest_ticks_and_does_not_invent_a_missing_sample() {
        let reading = processor(
            "cpu  12 13 14 15 16 17 18 19 20 21
cpu0 1
cpu1 2
intr 42
",
        )
        .unwrap();
        assert_eq!(field(&reading, "busy"), "93");
        assert_eq!(field(&reading, "total"), "124");
        assert_eq!(num(&reading, "cores"), Some(2));
        assert!(processor("cpu 1 2 3").is_none());
    }

    #[test]
    fn only_associations_and_completed_lan_neighbors_count_as_online() {
        let arp = "header
192.0.2.2 0x1 0x2 02:00:00:00:00:02 * br-lan
192.0.2.3 0x1 0x0 02:00:00:00:00:03 * br-lan
192.0.2.4 0x1 0x2 02:00:00:00:00:04 * wan
";
        let leases = parse(r#"{"dhcp_leases":[{"macaddr":"02:00:00:00:00:03","ipaddr":"192.0.2.3","hostname":"printer"}]}"#).unwrap();
        let hints =
            parse(r#"{"02:00:00:00:00:01":{"ip6addrs":["2001:db8::1"],"name":"phone"}}"#).unwrap();
        let list = combine_clients(
            &leases,
            &hints,
            &BTreeSet::from(["02:00:00:00:00:01".into()]),
            arp,
            &BTreeSet::from(["br-lan"]),
        );
        let rows = list.as_array().unwrap();
        assert_eq!(rows.len(), 3);
        let online: Vec<_> = rows
            .iter()
            .filter(|row| feature(row, "online"))
            .map(|row| field(row, "source"))
            .collect();
        assert_eq!(online, ["neighbor", "wifi"]);
        assert!(rows.iter().any(|row| field(row, "ip") == "2001:db8::1"));
        assert_eq!(field(rows.last().unwrap(), "source"), "lease");
    }
}
