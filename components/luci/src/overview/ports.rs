//! Port cards, PoE status and the two stock tooltips. No shell, sysfs or
//! filesystem bypass: even board metadata is read under the user's session.

mod topology;
use super::network::{Snapshot, natural, read};
use super::{
    Call, Json, Page, Session, config, escape, feature, fetch, field, item, members, num, rows,
    string, strings, units,
};
use crate::i18n::key;
use owrt_ubus::json::parse_unique;
use std::fmt::Write as _;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PortSummary {
    pub name: String,
    pub carrier: Option<bool>,
    pub speed: Option<i64>,
    pub zones: Vec<String>,
    pub networks: Vec<String>,
}

impl PortSummary {
    pub(super) fn state(&self) -> &'static str {
        match self.carrier {
            Some(true) => "up",
            Some(false) => "down",
            None => "unknown",
        }
    }
}

pub(super) struct Summary {
    pub html: String,
    pub ports: Vec<PortSummary>,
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

fn speed(page: &Page<'_>, link: &Json, carrier: bool) -> String {
    let duplex = field(link, "duplex");
    if let Some(mbps) = num(link, "speed").filter(|v| *v > 0)
        && !matches!(duplex, "" | "unknown")
    {
        let half = if duplex == "half" { " (H)" } else { "" };
        let title = page
            .t("Speed: %d Mbit/s, Duplex: %s")
            .replace("%d", &mbps.to_string())
            .replace("%s", &escape(duplex));
        let label = match mbps {
            ..1000 => format!("{mbps} M{half}"),
            1000 => format!("1 GbE{half}"),
            1001..1_000_000 => format!("{} GbE", mbps as f64 / 1000.),
            1_000_000..1_000_000_000 => format!("{} TbE", mbps as f64 / 1e6),
            _ => format!("{} PbE", mbps as f64 / 1e9),
        };
        format!(r#"<span title="{title}">{label}</span>"#)
    } else if carrier {
        page.t("Connected")
    } else {
        page.t("no link")
    }
}

fn pse_state(pse: &Json) -> &str {
    match field(pse, "c33-power-status") {
        "" => field(pse, "podl-power-status"),
        state => state,
    }
}

fn power(page: &Page<'_>, pse: &Json) -> String {
    let n = num(pse, "c33-actual-power").unwrap_or_default();
    let (color, text) = match pse_state(pse) {
        "delivering" if n > 0 => ("#000", format!("{:.1} W", n as f64 / 1000.)),
        "searching" => ("#000", page.t("searching")),
        "fault" | "otherfault" | "error" => ("#d9534f", page.t("fault")),
        "disabled" => ("#888", page.t("off")),
        _ => return String::new(),
    };
    format!(r#"<br><span style="color:{color}">⚡︎ {text}</span>"#)
}

fn stats(page: &Page<'_>, out: &mut String, info: &Json, pse: &Json) {
    let count = |name| num(info, name).unwrap_or_default();
    let _ = write!(
        out,
        r#"<div class="ifacebox-body"><div class="cbi-tooltip-container" style="text-align:left;font-size:80%">▲ {}<br>▼ {}{}<span class="cbi-tooltip"><span>"#,
        units(count("tx_bytes"), 1, false),
        units(count("rx_bytes"), 1, false),
        power(page, pse)
    );
    for (label, key) in [
        ("Received bytes", "rx_bytes"),
        ("Received packets", "rx_packets"),
        ("Received multicast", "multicast"),
        ("Receive errors", "rx_errors"),
        ("Receive dropped", "rx_dropped"),
        ("Transmitted bytes", "tx_bytes"),
        ("Transmitted packets", "tx_packets"),
        ("Transmit errors", "tx_errors"),
        ("Transmit dropped", "tx_dropped"),
    ] {
        item(
            out,
            &page.t(label),
            &units(count(key), 2, !key.ends_with("_bytes")),
        );
        out.push_str("<br>");
    }
    if let Some(n) = num(info, "collisions") {
        item(out, &page.t("Collisions seen"), &n.to_string());
    }
    if matches!(pse, Json::Object(_)) {
        if num(info, "collisions").is_some() {
            out.push_str("<br>");
        }
        let state = match pse_state(pse) {
            "" => page.t("unknown"),
            s => escape(s),
        };
        item(out, &page.t("PoE status"), &state);
        for (label, key) in [
            ("PoE power", "c33-actual-power"),
            ("PoE class", "c33-power-class"),
            ("PoE limit", "c33-available-power-limit"),
        ] {
            if let Some(n) = num(pse, key).filter(|n| *n != 0) {
                out.push_str("<br>");
                let text = if key == "c33-power-class" {
                    n.to_string()
                } else {
                    format!("{:.1} W", n as f64 / 1000.)
                };
                item(out, &page.t(label), &text);
            }
        }
    }
    out.push_str("</span></span></div></div>");
}

fn bar(page: &Page<'_>, out: &mut String, net: &Snapshot, port: &topology::Map<'_>, carrier: bool) {
    out.push_str(r#"<div class="ifacebox-head cbi-tooltip-container" style="display:flex">"#);
    let opacity = if carrier { "1" } else { "0.25" };
    let zones = if port.zones.is_empty() {
        &[""][..]
    } else {
        &port.zones[..]
    };
    for zone in zones {
        let _ = write!(
            out,
            r#"<div class="zonebadge" style="cursor:help;flex:1;height:3px;opacity:{opacity};{}"></div>"#,
            zone_style(zone)
        );
    }
    out.push_str(r#"<span class="cbi-tooltip left">"#);
    if port.networks.is_empty() {
        out.push_str(&page.t("Port is not part of any network"));
    } else {
        out.push_str(&escape(page.lang.plural(
            port.networks.len(),
            "Part of network:",
            "Part of networks:",
        )));
    }
    for &(iface, device, zone) in &port.networks {
        let title = zone.map_or_else(
            || page.t("No zone assigned"),
            |z| page.t("Part of zone %q").replace("%q", &escape(z)),
        );
        let (icon, description) = net.badge(page, device, true);
        let _ = write!(
            out,
            r#"<br><span class="ifacebadge" style="margin:.125em 0"><span class="zonebadge" title="{title}" style="{}"> </span> {}: <img title="{description}" src="/luci-static/resources/icons/{icon}.svg"></span>"#,
            zone_style(zone.unwrap_or_default()),
            escape(iface)
        );
    }
    out.push_str("</span></div>");
}

pub(super) fn summary(bus: &mut impl Call, s: &Session, net: &Snapshot) -> Vec<PortSummary> {
    read_ports(None, bus, s, net).ports
}

pub(super) fn render(page: &Page<'_>, bus: &mut impl Call, s: &Session, net: &Snapshot) -> Summary {
    read_ports(Some(page), bus, s, net)
}

fn read_ports(
    page: Option<&Page<'_>>,
    bus: &mut impl Call,
    s: &Session,
    net: &Snapshot,
) -> Summary {
    let mut out = String::from(
        r#"<div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(70px, 1fr));margin-bottom:1em">"#,
    );
    let firewall = config(bus, s, "firewall");
    let ports = topology::map(&net.config, &firewall);
    let mut summaries = Vec::new();
    for name in known(bus, s) {
        let dev = net.device(&name);
        let link = dev.get("link").unwrap_or(&Json::Null);
        let carrier = feature(link, "carrier");
        let fallback = topology::Map::default();
        let membership = ports.get(name.as_str()).unwrap_or(&fallback);
        if super::traffic::physical_name(&name) {
            summaries.push(PortSummary {
                name: name.clone(),
                carrier: match link.get("carrier") {
                    Some(Json::Bool(value)) => Some(*value),
                    _ => None,
                },
                speed: num(link, "speed")
                    .filter(|v| *v > 0 && !matches!(field(link, "duplex"), "" | "unknown")),
                zones: membership.zones.iter().map(|v| (*v).to_owned()).collect(),
                networks: membership
                    .networks
                    .iter()
                    .map(|(iface, _, _)| (*iface).to_owned())
                    .collect(),
            });
        }
        let Some(page) = page else { continue };
        let status = s
            .invoke(bus, "network.device", "status", [("name", string(&name))])
            .unwrap_or(Json::Null);
        let pse = status.get("pse").unwrap_or(&Json::Null);
        let powered =
            pse_state(pse) == "delivering" && num(pse, "c33-actual-power").is_some_and(|n| n > 0);
        let icon = if carrier { "up" } else { "down" };
        let prefix = if powered { "pse_" } else { "" };
        let _ = write!(
            out,
            r#"<div class="ifacebox" style="margin:.25em;min-width:70px;max-width:100px"><div class="ifacebox-head" style="font-weight:bold">{}</div><div class="ifacebox-body"><img src="/luci-static/resources/icons/port_{prefix}{icon}.svg"><br>{}</div>"#,
            escape(&name),
            speed(page, link, carrier)
        );
        bar(page, &mut out, net, membership, carrier);
        stats(page, &mut out, dev.get("stats").unwrap_or(&Json::Null), pse);
        out.push_str("</div>");
    }
    out.push_str("</div>");
    Summary {
        html: out,
        ports: summaries,
    }
}
