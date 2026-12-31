//! Configured interface → non-recursive VLAN and bridge graph → front-panel ports.
//! Retain identities borrowed from this request's UCI snapshot. Do not expand a
//! bridge once for every path through it, even with a malformed cyclic topology.

use super::{Json, field, members, natural, strings};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Bridge<'a> {
    filtering: bool,
    ports: BTreeSet<&'a str>,
    vlans: BTreeMap<&'a str, &'a Json>,
}

#[derive(Default)]
struct Graph<'a> {
    bridges: BTreeMap<&'a str, Bridge<'a>>,
    tags: BTreeMap<&'a str, (&'a str, &'a str)>,
}

fn valid_tag(id: &str) -> bool {
    (1..=4).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_digit())
        && id.parse::<u16>().is_ok_and(|v| v <= 4095)
}

fn port(spec: &str) -> &str {
    match spec.rsplit_once(':') {
        Some((port, flags))
            if !flags.is_empty() && flags.bytes().all(|c| matches!(c, b'u' | b't' | b'*')) =>
        {
            port
        }
        _ => spec,
    }
}

fn sections<'a>(config: &'a Json, kind: &'static str) -> impl Iterator<Item = (&'a str, &'a Json)> {
    members(config)
        .iter()
        .filter(move |(_, v)| field(v, ".type") == kind)
        .map(|(name, section)| (name.as_str(), section))
}

impl<'a> Graph<'a> {
    fn from_config(config: &'a Json) -> Self {
        let mut graph = Self::default();
        for (_, cfg) in sections(config, "bridge-vlan") {
            let parent = field(cfg, "device");
            let tag = field(cfg, "vlan");
            if parent.is_empty() || !valid_tag(tag) {
                continue;
            }
            let bridge = graph.bridges.entry(parent).or_default();
            bridge.filtering = true;
            bridge
                .ports
                .extend(strings(cfg, "ports").into_iter().map(port));
            bridge.vlans.insert(tag, cfg);
            for alias in strings(cfg, "alias") {
                bridge.vlans.insert(alias, cfg);
            }
        }
        for (_, cfg) in sections(config, "device") {
            let name = field(cfg, "name");
            if name.is_empty() {
                continue;
            }
            match field(cfg, "type") {
                "bridge" => {
                    let bridge = graph.bridges.entry(name).or_default();
                    if let "0" | "1" = field(cfg, "vlan_filtering") {
                        bridge.filtering = field(cfg, "vlan_filtering") == "1";
                    }
                    bridge.ports.extend(strings(cfg, "ports"));
                }
                "8021q" | "8021ad" => {
                    let parent = field(cfg, "ifname");
                    let tag = field(cfg, "vid");
                    if !parent.is_empty() && !tag.is_empty() {
                        graph.tags.insert(name, (parent, tag));
                    }
                }
                _ => {}
            }
        }
        graph
    }

    fn leaves(&self, dev: &'a str) -> BTreeSet<&'a str> {
        let mut leaves = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut stack = vec![dev];
        while let Some(name) = stack.pop() {
            if name.is_empty() || !seen.insert(name) {
                continue;
            }
            if let Some(bridge) = self.bridges.get(name) {
                stack.extend(bridge.ports.iter().copied());
                continue;
            }
            let tag = self
                .tags
                .get(name)
                .copied()
                .or_else(|| name.rsplit_once('.'));
            if let Some((parent, id)) = tag {
                if let Some(br) = self.bridges.get(parent) {
                    if !br.filtering {
                        stack.extend(br.ports.iter().copied());
                        continue;
                    }
                    if let Some(cfg) = br.vlans.get(id) {
                        stack.extend(strings(cfg, "ports").into_iter().map(port));
                        continue;
                    }
                } else if self.tags.contains_key(name) || valid_tag(id) {
                    stack.push(parent);
                    continue;
                }
            }
            leaves.insert(name);
        }
        leaves
    }
}

#[derive(Default)]
pub(in crate::overview) struct Map<'a> {
    pub networks: Vec<(&'a str, &'a str, Option<&'a str>)>,
    pub zones: Vec<&'a str>,
}

pub(in crate::overview) fn map<'a>(
    network: &'a Json,
    firewall: &'a Json,
) -> BTreeMap<&'a str, Map<'a>> {
    let graph = Graph::from_config(network);
    let mut membership: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (_, zone) in sections(firewall, "zone") {
        let name = field(zone, "name");
        if name.is_empty() {
            continue;
        }
        for entry in strings(zone, "network") {
            membership.entry(entry).or_default().push(name);
        }
    }
    let mut map = BTreeMap::new();
    for (iface, cfg) in sections(network, "interface") {
        let Some(device) = strings(cfg, "device")
            .first()
            .and_then(|v| v.split([':', '/']).next())
        else {
            continue;
        };
        let zones = membership.get(iface).map_or(&[][..], Vec::as_slice);
        for p in graph.leaves(device) {
            let entry = map.entry(p).or_insert_with(Map::default);
            entry.networks.push((iface, device, zones.last().copied()));
            entry.zones.extend_from_slice(zones);
        }
    }
    for entry in map.values_mut() {
        entry.zones.sort_by(|a, b| natural(a, b));
        entry.zones.dedup();
        entry.networks.sort_by(|a, b| natural(a.0, b.0));
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn vlan_alias_qinq_cycles_and_zone_fanout() {
        let net=parse(r#"{
        "br":{".type":"device","type":"bridge","name":"br-lan","ports":["lan1","lan2","br-lan"]},
        "tag":{".type":"bridge-vlan","device":"br-lan","vlan":"2","alias":["guest"],"ports":["lan2:u*","lan3.1:t"]},
        "tunnel":{".type":"device","type":"8021ad","name":"tag","ifname":"br-lan","vid":"guest"},
        "bad":{".type":"bridge-vlan","device":"br-lan","vlan":"4096","ports":["wan"]},
        "all":{".type":"interface","device":"br-lan"},
        "iot":{".type":"interface","device":"tag.7"}
        }"#).unwrap();
        let firewall=parse(r#"{"a":{".type":"zone","name":"iot2","network":["iot","all"]},"b":{".type":"zone","name":"iot10","network":"iot"}}"#).unwrap();
        let by_port = map(&net, &firewall);
        assert_eq!(
            by_port.keys().copied().collect::<Vec<_>>(),
            ["lan1", "lan2", "lan3"]
        );
        assert_eq!(by_port["lan1"].zones, ["iot2"]);
        assert_eq!(by_port["lan2"].zones, ["iot2", "iot10"]);
        assert_eq!(by_port["lan3"].networks[1], ("iot", "tag.7", Some("iot10")));
    }
    #[test]
    fn disabled_filtering_does_not_exclude_other_ports() {
        let net=parse(r#"{"br":{".type":"device","type":"bridge","name":"br0","ports":["a","b"],"vlan_filtering":"0"},"one":{".type":"bridge-vlan","device":"br0","vlan":"1","ports":["a"]}}"#).unwrap();
        let graph = Graph::from_config(&net);
        assert_eq!(graph.leaves("br0.1"), BTreeSet::from(["a", "b"]));
        assert_eq!(graph.leaves("eth0.4096"), BTreeSet::from(["eth0.4096"]));
    }
}
