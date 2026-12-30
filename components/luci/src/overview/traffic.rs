//! Byte counters already present in the overview's network snapshot. Rates are
//! computed in the browser from consecutive snapshots; no counters are stored
//! or invented on the router.

use super::{Json, Network, field, natural, num, rows, strings};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    Wan,
    Ports,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Counter {
    pub device: String,
    pub rx: u64,
    pub tx: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub scope: Scope,
    pub counters: Vec<Counter>,
}

#[derive(Clone)]
struct Candidate {
    counter: Counter,
    base: String,
    layered: bool,
}

fn bytes(stats: &Json, key: &str) -> Option<u64> {
    match stats.get(key)? {
        Json::Int(n) if *n >= 0 => Some(*n as u64),
        Json::Float(n) if n.is_finite() && *n >= 0. && *n <= u64::MAX as f64 => Some(*n as u64),
        _ => None,
    }
}

fn counter(device: &str, data: &Json) -> Option<Counter> {
    let stats = data.get("stats")?;
    Some(Counter {
        device: device.to_owned(),
        rx: bytes(stats, "rx_bytes")?,
        tx: bytes(stats, "tx_bytes")?,
    })
}

pub(super) fn default_route(route: &Json) -> bool {
    matches!(field(route, "target"), "0.0.0.0" | "::")
        && num(route, "mask") == Some(0)
        && matches!(
            route.get("table"),
            None | Some(Json::Null | Json::Int(0) | Json::Bool(false))
        )
}

pub(super) fn physical_name(name: &str) -> bool {
    name != "lo"
        && ![
            "@", "br-", "ppp", "wg", "tun", "gre", "sit", "ip6", "veth", "bat", "mesh",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        && !name.contains('.')
}

fn layered_device(name: &str, data: &Json) -> bool {
    !physical_name(name)
        || matches!(data.get("wireless"), Some(Json::Bool(true)))
        || matches!(data.get("bridge"), Some(Json::Bool(true)))
        || !strings(data, "ports").is_empty()
        || matches!(
            field(data, "devtype"),
            "bridge" | "vlan" | "tunnel" | "wireguard" | "wlan" | "alias" | "vrf"
        )
}

fn physical_counter(name: &str, data: &Json) -> Option<Counter> {
    if layered_device(name, data) || !matches!(field(data, "devtype"), "dsa" | "ethernet") {
        return None;
    }
    counter(name, data)
}

fn wan_candidate(
    net: &Network,
    state: &Json,
    macs: &BTreeMap<&str, (i64, i64)>,
) -> Option<Candidate> {
    let l3 = field(state, "l3_device");
    let raw_base = field(state, "device");
    let base = if raw_base.is_empty() { l3 } else { raw_base };
    // A physical WAN may still have readable MAC counters when ubus omits
    // its software statistics. A PPPoE link directly over the dedicated DSA
    // WAN also has a single counter for both IPv4 and IPv6, including offload.
    // Never substitute an aggregate parent for a VLAN, bridge or VPN.
    if !base.is_empty()
        && !layered_device(base, net.device(base))
        && (l3.is_empty() || l3 == base || (base == "wan" && field(state, "proto") == "pppoe"))
        && let Some(&(rx, tx)) = macs.get(base)
    {
        return Some(Candidate {
            counter: Counter {
                device: base.to_owned(),
                rx: rx.try_into().ok()?,
                tx: tx.try_into().ok()?,
            },
            base: base.to_owned(),
            layered: false,
        });
    }
    let (name, data, value) = if !l3.is_empty()
        && let Some(value) = counter(l3, net.device(l3))
    {
        (l3, net.device(l3), value)
    } else if !base.is_empty()
        && let Some(value) = counter(base, net.device(base))
    {
        (base, net.device(base), value)
    } else {
        return None;
    };
    Some(Candidate {
        counter: value,
        base: base.to_owned(),
        layered: l3 != base || layered_device(name, data),
    })
}

fn resolve_wan(candidates: Vec<Candidate>) -> Vec<Candidate> {
    // A v4 and v6 interface sharing one tunnel report the same counter once.
    let mut unique: BTreeMap<String, Candidate> = BTreeMap::new();
    for candidate in candidates {
        unique
            .entry(candidate.counter.device.clone())
            .or_insert(candidate);
    }
    let mut groups: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
    for candidate in unique.into_values() {
        let key = if candidate.base.is_empty() {
            format!("\0{}", candidate.counter.device)
        } else {
            candidate.base.clone()
        };
        groups.entry(key).or_default().push(candidate);
    }
    let mut selected = Vec::new();
    for group in groups.into_values() {
        let mut layered: Vec<_> = group.iter().filter(|item| item.layered).cloned().collect();
        if !layered.is_empty() {
            // A counted tunnel wins over its underlying physical device. Two
            // distinct layers on one base cannot be added safely.
            if layered.len() == 1 {
                selected.extend(layered.pop());
            }
        } else if group.len() == 1 {
            selected.extend(group);
        }
    }
    selected.sort_by(|a, b| natural(&a.counter.device, &b.counter.device));
    selected
}

fn select_fallback<'a>(devices: impl IntoIterator<Item = (&'a str, &'a Json)>) -> Vec<Counter> {
    let mut candidates: Vec<(Counter, String)> = Vec::new();
    let mut dsa_ports = 0;
    for (name, data) in devices {
        let kind = field(data, "devtype");
        if kind == "dsa" && !layered_device(name, data) {
            dsa_ports += 1;
        }
        if let Some(counter) = physical_counter(name, data) {
            candidates.push((counter, kind.to_owned()));
        }
    }
    // On DSA, eth0 is the CPU/master path and its counters can include every
    // user port. Keep the user ports only; an unknown aggregate is not added.
    if dsa_ports > 0 {
        if candidates.iter().filter(|(_, kind)| kind == "dsa").count() != dsa_ports {
            return Vec::new();
        }
        candidates.retain(|(_, kind)| kind == "dsa");
    }
    candidates.sort_by(|a, b| natural(&a.0.device, &b.0.device));
    candidates.into_iter().map(|(counter, _)| counter).collect()
}

pub(super) fn collect(net: &Network, macs: &BTreeMap<&str, (i64, i64)>) -> Snapshot {
    let mut had_wan = false;
    let mut candidates = Vec::new();
    // netifd can report the dynamically created IPv6 sibling on the PPP
    // device itself. Give both rows the same parent before deduplication.
    let mut ppp_wan = None;
    if macs.contains_key("wan") {
        ppp_wan = net.states().map(|(_, row)| row).find(|row| {
            field(row, "proto") == "pppoe"
                && field(row, "device") == "wan"
                && !field(row, "l3_device").is_empty()
        });
    }
    for (_, state) in net.states() {
        if !rows(state, "route").iter().any(default_route) {
            continue;
        }
        let l3 = field(state, "l3_device");
        let base = field(state, "device");
        let route_device = if l3.is_empty() { base } else { l3 };
        if matches!(route_device, "" | "lo") {
            continue;
        }
        had_wan = true;
        let source = ppp_wan
            .filter(|ppp| field(ppp, "l3_device") == l3)
            .unwrap_or(state);
        if let Some(candidate) = wan_candidate(net, source, macs) {
            candidates.push(candidate);
        }
    }
    let selected = resolve_wan(candidates);
    if !selected.is_empty() {
        return Snapshot {
            scope: Scope::Wan,
            counters: selected.into_iter().map(|item| item.counter).collect(),
        };
    }
    // A default WAN without readable counters must not be replaced by LAN
    // counters and presented as the WAN. Only use the fallback when no WAN
    // route was present, and only from conservative physical-port counters.
    if had_wan {
        return Snapshot {
            scope: Scope::None,
            counters: Vec::new(),
        };
    }
    let counters = select_fallback(net.device_names().map(|name| (name, net.device(name))));
    Snapshot {
        scope: if counters.is_empty() {
            Scope::None
        } else {
            Scope::Ports
        },
        counters,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;

    fn candidate(name: &str, base: &str, layered: bool) -> Candidate {
        Candidate {
            counter: Counter {
                device: name.into(),
                rx: 1,
                tx: 2,
            },
            base: base.into(),
            layered,
        }
    }

    #[test]
    fn counters_are_exact_nonnegative_integers_or_finite_nonnegative_numbers() {
        let stats = parse(r#"{"rx_bytes":12,"tx_bytes":34.5}"#).unwrap();
        assert_eq!(bytes(&stats, "rx_bytes"), Some(12));
        assert_eq!(bytes(&stats, "tx_bytes"), Some(34));
        for bad in [r#""12""#, r#"-1"#] {
            assert_eq!(bytes(&parse(bad).unwrap(), "x"), None);
        }
        assert_eq!(bytes(&Json::Float(f64::INFINITY), "x"), None);
    }

    #[test]
    fn default_route_uses_the_main_table_only_and_requires_a_full_mask() {
        for route in [
            r#"{"target":"0.0.0.0","mask":0}"#,
            r#"{"target":"::","mask":0,"table":0}"#,
            r#"{"target":"0.0.0.0","mask":0,"table":false}"#,
        ] {
            assert!(default_route(&parse(route).unwrap()));
        }
        for route in [
            r#"{"target":"0.0.0.0","mask":1}"#,
            r#"{"target":"::","mask":0,"table":128}"#,
            r#"{"target":"192.0.2.0","mask":24}"#,
        ] {
            assert!(!default_route(&parse(route).unwrap()));
        }
    }

    #[test]
    fn dedicated_wan_includes_offloaded_bytes_even_with_an_ipv6_sibling() {
        let net = Network::reported(parse(r#"{"interface":[
            {"interface":"wan_6","l3_device":"pppoe-wan","device":"pppoe-wan","route":[{"target":"::","mask":0}]},
            {"interface":"wan","proto":"pppoe","l3_device":"pppoe-wan","device":"wan","route":[{"target":"0.0.0.0","mask":0}]}
        ]}"#).unwrap());
        let macs = BTreeMap::from([("wan", (1300, 700))]);
        assert_eq!(
            collect(&net, &macs).counters,
            [Counter {
                device: "wan".into(),
                rx: 1300,
                tx: 700
            }]
        );
        let vlan = Network::reported(parse(r#"{"interface":[{"interface":"wan","device":"wan","l3_device":"wan.1","route":[{"target":"0.0.0.0","mask":0}]}]}"#).unwrap());
        assert_eq!(collect(&vlan, &macs).scope, Scope::None);
    }

    #[test]
    fn wan_deduplicates_a_shared_tunnel_and_never_adds_its_base() {
        for order in [false, true] {
            let mut input = vec![
                candidate("pppoe-wan", "eth1", true),
                candidate("eth1", "eth1", false),
            ];
            if order {
                input.reverse();
            }
            let result = resolve_wan(input);
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].counter.device, "pppoe-wan");
        }
        let duplicate = resolve_wan(vec![
            candidate("pppoe-wan", "eth1", true),
            candidate("pppoe-wan", "eth1", true),
        ]);
        assert_eq!(duplicate.len(), 1);
    }

    #[test]
    fn ambiguous_layers_are_omitted_instead_of_stacked() {
        assert!(
            resolve_wan(vec![
                candidate("pppoe-wan", "eth1", true),
                candidate("wg0", "eth1", true),
            ])
            .is_empty()
        );
        assert!(
            resolve_wan(vec![
                candidate("eth0", "master", false),
                candidate("eth1", "master", false),
            ])
            .is_empty()
        );
    }

    #[test]
    fn fallback_excludes_virtual_devices_and_requires_both_counters() {
        let dev = parse(r#"{"devtype":"dsa","stats":{"rx_bytes":1,"tx_bytes":2}}"#).unwrap();
        assert_eq!(physical_counter("wan", &dev).unwrap().rx, 1);
        let bridge = parse(r#"{"devtype":"bridge","stats":{"rx_bytes":1,"tx_bytes":2}}"#).unwrap();
        assert_eq!(physical_counter("br-lan", &bridge), None);
        let wireless =
            parse(r#"{"devtype":"ethernet","wireless":true,"stats":{"rx_bytes":1,"tx_bytes":2}}"#)
                .unwrap();
        assert_eq!(physical_counter("phy0-ap0", &wireless), None);
        let partial = parse(r#"{"devtype":"ethernet","stats":{"rx_bytes":1}}"#).unwrap();
        assert_eq!(physical_counter("eth0", &partial), None);
    }

    #[test]
    fn fallback_counts_dsa_user_ports_not_the_cpu_master() {
        let devices = BTreeMap::from([
            (
                "eth0",
                parse(r#"{"devtype":"ethernet","stats":{"rx_bytes":999,"tx_bytes":999}}"#).unwrap(),
            ),
            (
                "wan",
                parse(r#"{"devtype":"dsa","stats":{"rx_bytes":40,"tx_bytes":30}}"#).unwrap(),
            ),
            (
                "lan1",
                parse(r#"{"devtype":"dsa","stats":{"rx_bytes":20,"tx_bytes":10}}"#).unwrap(),
            ),
        ]);
        let selected = select_fallback(devices.iter().map(|(&name, data)| (name, data)));
        assert_eq!(
            selected
                .iter()
                .map(|c| c.device.as_str())
                .collect::<Vec<_>>(),
            ["lan1", "wan"]
        );
    }

    #[test]
    fn fallback_does_not_call_the_cpu_master_physical_when_a_dsa_port_lacks_stats() {
        let devices = BTreeMap::from([
            (
                "eth0",
                parse(r#"{"devtype":"ethernet","stats":{"rx_bytes":999,"tx_bytes":999}}"#).unwrap(),
            ),
            ("lan1", parse(r#"{"devtype":"dsa"}"#).unwrap()),
        ]);
        assert!(select_fallback(devices.iter().map(|(&name, data)| (name, data))).is_empty());
    }
}
