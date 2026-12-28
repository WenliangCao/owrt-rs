//! A UCI device can be absent from the kernel. Conversely a live device
//! or a bridge VLAN can be configured for the first time, but has no UCI
//! section to remove. Keep that distinction instead of inventing handles.
use super::super::{flag, values};
use super::{Packages, Page, Rows, display, escape, state::Live, text};
use crate::overview::natural;
use owrt_ubus::json::Json;
use std::{collections::BTreeSet, fmt::Write as _};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Plain,
    Q,
    Ad,
    Bridge,
    Bond,
    Tunnel,
    Mac,
    Veth,
    Vrf,
}

impl Kind {
    pub fn of(kind: Option<&str>) -> Self {
        match kind {
            Some("8021q" | "vlan") => Self::Q,
            Some("8021ad") => Self::Ad,
            Some("bridge") => Self::Bridge,
            Some("bonding") => Self::Bond,
            Some("tunnel") => Self::Tunnel,
            Some("macvlan") => Self::Mac,
            Some("veth") => Self::Veth,
            Some("vrf") => Self::Vrf,
            _ => Self::Plain,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Q => "8021q",
            Self::Ad => "8021ad",
            Self::Bridge => "bridge",
            Self::Bond => "bonding",
            Self::Tunnel => "tunnel",
            Self::Mac => "macvlan",
            Self::Veth => "veth",
            Self::Vrf => "vrf",
            Self::Plain => "",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Q => "VLAN (802.1q)",
            Self::Ad => "VLAN (802.1ad)",
            Self::Bridge => "Bridge device",
            Self::Bond => "Aggregation device",
            Self::Tunnel => "Tunnel device",
            Self::Mac => "MAC VLAN",
            Self::Veth => "Virtual Ethernet",
            Self::Vrf => "Virtual Routing and Forwarding (VRF)",
            Self::Plain => "Network device",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Origin<'a> {
    Configured(&'a str, &'a Json),
    Available,
}

pub(super) struct Device<'a> {
    pub name: String,
    pub origin: Origin<'a>,
    pub kind: Kind,
    pub present: bool,
}

impl Device<'_> {
    pub fn id(&self) -> String {
        match self.origin {
            Origin::Available => format!("dev:{}", self.name),
            Origin::Configured(id, _) => id.to_owned(),
        }
    }
    pub fn config(&self) -> &Json {
        match self.origin {
            Origin::Available => &Json::Null,
            Origin::Configured(_, v) => v,
        }
    }
}

pub(super) fn list<'a>(cfg: &'a Packages, live: &Live) -> Vec<Device<'a>> {
    let mut seen = BTreeSet::new();
    let mut available = BTreeSet::new();
    for name in live.links.physical_names() {
        let dev = live.links.device(name);
        if flag(dev, "wireless") && !dev.get("flags").is_some_and(|f| flag(f, "up")) {
            continue;
        }
        available.insert(name.to_owned());
    }
    let mut rows = Vec::new();
    for (id, row) in cfg.network.iter() {
        match text(row, ".type") {
            Some("device") => {
                let name = text(row, "name").unwrap_or("?");
                let kind = text(row, "type").filter(|v| !v.is_empty());
                rows.push(Device {
                    name: name.to_owned(),
                    origin: Origin::Configured(id, row),
                    kind: Kind::of(kind),
                    present: kind.is_some(),
                });
                seen.insert(name);
            }
            Some("bridge-vlan") if text(row, "local") != Some("0") => {
                let Some(dev) = text(row, "device") else {
                    continue;
                };
                let Some(vid) = text(row, "vlan")
                    .and_then(|v| v.parse::<u16>().ok())
                    .filter(|n| *n <= 4095)
                else {
                    continue;
                };
                if let Some(alias) = text(row, "alias").filter(|a| !a.is_empty()) {
                    available.insert(format!("{dev}.{alias}"));
                } else {
                    available.insert(format!("{dev}.{vid}"));
                }
            }
            _ => {}
        }
    }
    // Local bridge VLANs can appear after their device stanzas in UCI.
    for dev in &mut rows {
        dev.present |= available.contains(&dev.name);
    }
    rows.sort_by(|a, b| natural(&a.name, &b.name));
    let configured = rows.len();
    for name in available {
        if seen.contains(name.as_str()) {
            continue;
        }
        let runtime = live.links.device(&name);
        let kind = if name.contains('.') {
            Kind::Q
        } else {
            Kind::of(text(runtime, "devtype"))
        };
        rows.push(Device {
            name,
            origin: Origin::Available,
            kind,
            present: true,
        });
    }
    rows[configured..].sort_by(|a, b| natural(&a.name, &b.name));
    rows
}

fn cell(out: &mut String, p: &Page, name: &str, title: &str, configured: Option<&str>, live: &str) {
    let title = p.t(title);
    let _ = write!(
        out,
        r#"<td class="td cbi-value-field" data-title="{title}" data-name="{name}" data-widget="CBI.DummyValue">"#
    );
    if let Some(value) = configured.filter(|v| !v.is_empty()) {
        let _ = write!(
            out,
            r#"<strong data-tooltip="{}">{}</strong>"#,
            p.t("The value is overridden by configuration."),
            escape(value)
        );
    } else {
        out.push_str(&escape(live));
    }
    out.push_str("</td>");
}

pub(super) fn table(out: &mut String, p: &Page, cfg: &Packages, live: &Live, can_write: bool) {
    out.push_str(r#"<table class="table cbi-section-table" aria-labelledby="net-device-title"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles anonymous">"#);
    for name in ["Device", "Type", "MAC Address", "MTU"] {
        let _ = write!(
            out,
            r#"<th class="th cbi-section-table-cell" data-widget="CBI.DummyValue">{}</th>"#,
            p.t(name)
        );
    }
    out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr></thead><tbody class="tbody cbi-section-tbody">"#);
    let devices = list(cfg, live);
    if devices.is_empty() {
        super::render::empty(out, p);
    }
    for dev in devices {
        let id = escape(&dev.id());
        let muted = matches!(dev.origin, Origin::Available);
        let style = if muted { r#" style="opacity:.5""# } else { "" };
        let _ = write!(
            out,
            r#"<tr id="cbi-network-{id}" class="tr cbi-section-table-row" data-sid="{id}" data-section-id="{id}"><td class="td cbi-value-field" data-title="{}" data-name="name" data-widget="CBI.DummyValue"><span class="ifacebadge">"#,
            p.t("Device")
        );
        display::icon(
            out,
            p,
            live,
            &cfg.network,
            dev.present.then_some(&dev.name),
            false,
            muted,
        );
        let _ = write!(
            out,
            r#"<span{style}>{}</span></span></td>"#,
            escape(&dev.name)
        );
        let raw = live.links.device(&dev.name);
        let configured = dev.config();
        cell(out, p, "type", "Type", None, p.lang.tr(dev.kind.label()));
        cell(
            out,
            p,
            "macaddr",
            "MAC Address",
            text(configured, "macaddr")
                .map(str::to_ascii_uppercase)
                .as_deref(),
            &text(raw, "mac").unwrap_or("-").to_ascii_uppercase(),
        );
        let mtu = match raw.get("mtu") {
            Some(Json::Int(n)) if *n > 0 => n.to_string(),
            _ => "-".to_owned(),
        };
        cell(out, p, "mtu", "MTU", text(configured, "mtu"), &mtu);
        let edit = p.t("Configure…");
        let disabled = if muted {
            " disabled"
        } else if !can_write {
            r#" aria-disabled="true""#
        } else {
            ""
        };
        let _ = write!(
            out,
            r#"<td class="td cbi-section-table-cell nowrap cbi-section-actions"><div><button title="{edit}" class="btn cbi-button cbi-button-edit" data-action="device-edit">{edit}</button><button title="{}" class="btn cbi-button cbi-button-remove" data-action="device-remove"{disabled}>{}</button></div></td></tr>"#,
            p.t("Remove related device settings from the configuration"),
            p.t("Unconfigure")
        );
    }
    out.push_str("</tbody></table>");
    super::render::add(out, p, "device-add", "Add device configuration…", can_write);
}

/// LuCI `getPorts()` after `initNetworkState` and `getDevices`: a live
/// device flagged `bridge` lists its members under `ports`, members that
/// are ignored netdevs drop out, and local bridge VLAN ports join from UCI.
/// Order is `deviceSort`: wireless after wired, then natural name order.
pub(super) fn ports<'a>(cfg: &'a Rows, name: &str, live: &'a Live) -> Vec<&'a str> {
    let links = &live.links;
    let dev = links.device(name);
    let mut members: Vec<&str> = if flag(dev, "bridge") {
        values(dev, "ports")
            .into_iter()
            .filter(|port| !matches!(links.device(port), Json::Null))
            .collect()
    } else {
        Vec::new()
    };
    for (_, row) in cfg
        .iter()
        .filter(|(_, row)| bridge_vlan(row) && text(row, "device") == Some(name))
    {
        members.extend(
            values(row, "ports")
                .into_iter()
                .filter_map(|port| port.split(':').next().filter(|port| !port.is_empty())),
        );
    }
    let wireless = |port: &str| text(links.device(port), "devtype") == Some("wlan");
    members.sort_by(|a, b| wireless(a).cmp(&wireless(b)).then_with(|| natural(a, b)));
    members.dedup();
    members
}

/// A local bridge VLAN whose `+vlan` is a number in 0..=4095, as
/// `getDevices` admits it (JS `+""` is 0; a missing option is NaN).
fn bridge_vlan(row: &Json) -> bool {
    let vid = text(row, "vlan").map(|vid| match vid.trim() {
        "" => Some(0.0),
        vid => vid.parse::<f64>().ok().filter(|vid| vid.is_finite()),
    });
    text(row, ".type") == Some("bridge-vlan")
        && text(row, "local") != Some("0")
        && matches!(vid, Some(Some(vid)) if (0.0..=4095.0).contains(&vid))
}

/// LuCI `isBridgePort(dev)`: a member of a live or bridge-VLAN bridge, or
/// listed in the `ifname` of a legacy `type bridge` section.
pub(super) fn bridge_port(cfg: &Rows, live: &Live, name: &str) -> bool {
    let bases = live.links.device_names().chain(
        cfg.iter()
            .filter(|(_, row)| bridge_vlan(row))
            .filter_map(|(_, row)| text(row, "device")),
    );
    let mut bases = bases.collect::<Vec<_>>();
    bases.sort_unstable();
    bases.dedup();
    bases
        .iter()
        .any(|base| ports(cfg, base, live).contains(&name))
        || cfg.iter().any(|(_, row)| {
            matches!(text(row, ".type"), Some("interface" | "device"))
                && text(row, "type") == Some("bridge")
                && values(row, "ifname").contains(&name)
        })
}
