//! Physical port membership for the console and shared firewall zone colours.

mod topology;
use super::network::{Snapshot, natural, read};
use super::{Call, Json, Session, config, fetch, field, members, rows, strings};
use crate::i18n::key;
use owrt_ubus::json::parse_unique;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PortSummary {
    pub name: String,
    pub zones: Vec<String>,
    pub networks: Vec<String>,
}

fn known(bus: &mut impl Call, s: &Session) -> Vec<String> {
    let ports = fetch(bus, s, "luci", "getBuiltinEthernetPorts");
    let mut list: Vec<_> = rows(&ports, "result")
        .iter()
        .map(|p| field(p, "device"))
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .collect();
    if list.is_empty()
        && let Some(board) =
            read(bus, s, "/etc/board.json").and_then(|v| parse_unique(v.as_bytes()).ok())
        && let Some(network) = board.get("network")
    {
        for role in ["lan", "wan"] {
            if let Some(group) = network.get(role) {
                if matches!(group.get("ports"), Some(Json::Array(_))) {
                    list.extend(strings(group, "ports").into_iter().map(str::to_owned));
                } else if let Some(name) = group.get("device").and_then(Json::as_str) {
                    list.push(name.to_owned());
                }
            }
        }
    }
    list.sort_by(|a, b| natural(a, b));
    list
}

fn color(zone: &str) -> (i32, i32, i32) {
    match zone {
        "" | "*" => (238, 238, 238),
        "lan" => (144, 240, 144),
        "wan" => (240, 144, 144),
        _ => {
            // LuCI tools.prng derives the same pastel for each firewall zone
            // using the high 31 bits of a wrapping 64-bit LCG.
            let mut state = u64::from(key(zone).wrapping_sub(1));
            let mut sample = |span: i32| {
                state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
                let v = ((state >> 33) % 0x7fff_ffff) as f64 / 0x7fff_ffff as f64;
                (v * f64::from(span)).floor() as i32
            };
            let r = 1 + sample(128);
            let g = 1 + sample(128);
            let lo = (128 - r - g).max(0);
            let hi = if r + g < 128 { 128 } else { 255 - r - g };
            let b = lo + sample(hi - lo);
            (255 - r, 255 - g, 255 - b)
        }
    }
}

// LuCI paints the DNAT destination directly. Its dark theme only adjusts
// badges declaring --zone-color-rgb, not these fixed backgrounds.
pub(crate) fn zone_background(zone: &str) -> String {
    let (r, g, b) = color(zone);
    format!("background-color:#{r:02x}{g:02x}{b:02x}")
}

pub(crate) fn zone_style(zone: &str) -> String {
    let (r, g, b) = color(zone);
    format!("--zone-color-rgb:{r}, {g}, {b}; background-color:rgb(var(--zone-color-rgb))")
}

pub(super) fn summary(bus: &mut impl Call, s: &Session, net: &Snapshot) -> Vec<PortSummary> {
    let firewall = config(bus, s, "firewall");
    let ports = topology::map(&net.config, &firewall);
    let mut summaries = Vec::new();
    for name in known(bus, s) {
        let fallback = topology::Map::default();
        let membership = ports.get(name.as_str()).unwrap_or(&fallback);
        if super::traffic::physical_name(&name) {
            summaries.push(PortSummary {
                name: name.clone(),
                zones: membership.zones.iter().map(|v| (*v).to_owned()).collect(),
                networks: membership
                    .networks
                    .iter()
                    .map(|(iface, _, _)| (*iface).to_owned())
                    .collect(),
            });
        }
    }
    summaries
}
