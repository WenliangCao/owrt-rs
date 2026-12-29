//! Page-local rendering of logical networks and actual kernel links.
//! Data stays in the CGI: a poll must not disclose PPP configuration or
//! transmit the full interface dump when only status labels are visible.
use super::super::flag;
use super::{
    Page, Rows, escape,
    state::{Interface, Live, State},
    text,
};
use crate::{
    html::uptime,
    overview::{uplink_families, zone_style},
};
use owrt_ubus::json::Json;
use std::fmt::Write as _;

fn array<'a>(j: &'a Json, key: &str) -> &'a [Json] {
    j.get(key).and_then(Json::as_array).unwrap_or_default()
}

fn integer(j: &Json, key: &str) -> Option<i64> {
    match j.get(key) {
        Some(Json::Int(n)) => Some(*n),
        _ => None,
    }
}

pub(super) fn reported(value: Option<&Json>) -> Option<bool> {
    match value {
        Some(Json::Bool(v)) => Some(*v),
        Some(Json::Int(0)) => Some(false),
        Some(Json::Int(1)) => Some(true),
        _ => None,
    }
}

// The interface tooltip uses %.2mB (SI units). The overview instead
// uses %1024mB (IEC units). Both advance only above the threshold.
fn volume(n: i64) -> String {
    let mut value = n as f64;
    let mut unit = "";
    for next in ["K", "M", "G", "T", "P", "E"] {
        if value <= 1000. {
            break;
        }
        value /= 1000.;
        unit = next;
    }
    if unit.is_empty() {
        return format!("{n} B");
    }
    // Exact halfway values round away from zero in Number.toFixed().
    if value * 8. == (value * 8.).trunc() && (value * 100.).fract() == 0.5 {
        value = (value * 100.).round() / 100.;
    }
    format!("{value:.2} {unit}B")
}

fn error(p: &Page, code: &str) -> String {
    p.t(match code {
        "CONNECT_FAILED" => "Connection attempt failed",
        "INVALID_ADDRESS" => "IP address is invalid",
        "INVALID_GATEWAY" => "Gateway address is invalid",
        "INVALID_LOCAL_ADDRESS" => "Local IP address is invalid",
        "MISSING_ADDRESS" => "IP address is missing",
        "MISSING_PEER_ADDRESS" => "Peer address is missing",
        "NO_DEVICE" => "Network device is not present",
        "NO_IFACE" | "NO_IFNAME" => "Unable to determine device name",
        "NO_WAN_ADDRESS" => "Unable to determine external IP address",
        "NO_WAN_LINK" => "Unable to determine upstream interface",
        "PEER_RESOLVE_FAIL" => "Unable to resolve peer host name",
        "PIN_FAILED" => "PIN code rejected",
        _ => return p.t("Unknown error (%s)").replace("%s", &escape(code)),
    })
}

fn cidr(row: &Json) -> Option<String> {
    let address = text(row, "address")?;
    let mask = integer(row, "mask")?;
    Some(format!("{}/{mask}", escape(address)))
}

fn field(out: &mut String, p: &Page, label: &str, content: &str) {
    let _ = write!(
        out,
        r#"<span class="nowrap"><strong>{}: </strong>{content}</span><br>"#,
        p.t(label)
    );
}

struct Link<'a> {
    name: &'a str,
    data: &'a Json,
    icon: &'static str,
    title: &'static str,
    up: Option<bool>,
}

impl<'a> Link<'a> {
    fn read(name: &'a str, live: &'a Live, cfg: &Rows) -> Self {
        let data = live.links.device(name);
        let ty = text(data, "devtype").unwrap_or_default();
        let kind = cfg
            .iter()
            .find(|(_, row)| {
                text(row, ".type") == Some("device") && text(row, "name") == Some(name)
            })
            .and_then(|(_, row)| text(row, "type"));
        let (icon, title) = match ty {
            _ if name.starts_with('@') => ("alias", "Alias Interface"),
            "wlan" => ("wifi", "Wireless Adapter"),
            "bridge" => ("bridge", "Bridge"),
            "wireguard" => ("wireguard", "WireGuard Interface"),
            "tunnel" => ("tunnel", "Tunnel Interface"),
            _ if name.starts_with("ppp-") || name.starts_with("pppoe-") => {
                ("tunnel", "Tunnel Interface")
            }
            "vlan" => ("vlan", "Software VLAN"),
            _ if name.contains('.') => ("vlan", "Software VLAN"),
            "dsa" => ("switch", "Switch port"),
            _ => match kind {
                Some("bridge") => ("bridge", "Bridge"),
                Some("8021q" | "8021ad") => ("vlan", "Software VLAN"),
                Some("vrf") => ("vrf", "Virtual Routing and Forwarding (VRF)"),
                _ => ("ethernet", "Ethernet Adapter"),
            },
        };
        let up = reported(data.get("flags").and_then(|f| f.get("up")));
        Self {
            name,
            data,
            icon,
            title,
            up,
        }
    }
    fn active(&self) -> bool {
        self.up.unwrap_or(self.icon == "alias")
    }
    fn mac(&self) -> Option<String> {
        text(self.data, "mac")
            .filter(|addr| !addr.is_empty())
            .map(|addr| escape(&addr.to_ascii_uppercase()))
    }
    fn carrier(&self, p: &Page) -> String {
        match reported(self.data.get("link").and_then(|link| link.get("carrier"))) {
            Some(true) => p.t("Present"),
            Some(false) => p.t("Absent"),
            None => p.t("Unknown"),
        }
    }
    fn traffic(&self, out: &mut String, p: &Page) {
        let stats = self.data.get("stats").unwrap_or(&Json::Null);
        for (label, bytes, packets) in [
            ("RX", "rx_bytes", "rx_packets"),
            ("TX", "tx_bytes", "tx_packets"),
        ] {
            let mut value = integer(stats, bytes)
                .filter(|n| *n >= 0)
                .map_or_else(|| "—".into(), volume);
            if let Some(n) = integer(stats, packets).filter(|n| *n >= 0) {
                let _ = write!(value, " ({n} {})", p.t("Pkts."));
            }
            field(out, p, label, &value);
        }
    }
}

pub(super) fn icon(
    out: &mut String,
    p: &Page,
    live: &Live,
    cfg: &Rows,
    name: Option<&str>,
    alias: bool,
    muted: bool,
) {
    let dev = name.map(|n| Link::read(n, live, cfg));
    let kind = dev.as_ref().map_or("ethernet", |d| d.icon);
    let front = if alias { "alias" } else { kind };
    let up = dev.as_ref().is_some_and(Link::active);
    let suffix = if up { "" } else { "_disabled" };
    let style = if muted { r#" style="opacity:.5""# } else { "" };
    let _ = write!(
        out,
        r#"<span class="cbi-tooltip-container"><img class="middle" src="/luci-static/resources/icons/{front}{suffix}.svg"{style}><span class="cbi-tooltip ifacebadge large"><img src="/luci-static/resources/icons/{kind}{suffix}.svg"><span class="left">"#
    );
    if let Some(d) = &dev {
        field(out, p, "Type", &p.t(d.title));
    }
    field(
        out,
        p,
        "Device",
        &dev.as_ref()
            .map_or_else(|| p.t("Not present"), |d| escape(d.name)),
    );
    let connected = match dev.as_ref().and_then(|d| d.up) {
        Some(true) => "yes",
        Some(false) => "no",
        None => "Unknown",
    };
    field(out, p, "Connected", &p.t(connected));
    if let Some(d) = &dev {
        if let Some(mac) = d.mac() {
            field(out, p, "MAC", &mac)
        }
        d.traffic(out, p);
    }
    out.truncate(out.len() - 4);
    out.push_str("</span></span></span>");
}

pub(super) fn choice(p: &Page, live: &Live, rows: &Rows, name: &str, absent: bool) -> String {
    let link = Link::read(name, live, rows);
    let icon = if absent { "ethernet" } else { link.icon };
    let suffix = if link.active() && !absent {
        ""
    } else {
        "_disabled"
    };
    let kind = p.t(if absent {
        "Absent Interface"
    } else {
        link.title
    });
    let label = escape(name);
    let title = format!("{kind}: &quot;{label}&quot;");
    let associations = rows
        .iter()
        .filter(|(_, row)| {
            text(row, ".type") == Some("interface") && text(row, "device") == Some(name)
        })
        .map(|(id, _)| escape(id))
        .collect::<Vec<_>>();
    let used = if absent || associations.is_empty() || name.starts_with('@') {
        String::new()
    } else {
        format!(" ({})", associations.join(", "))
    };
    format!(
        r#"<img title="{title}" src="/luci-static/resources/icons/{icon}{suffix}.svg"><span class="hide-open">{label}</span><span class="hide-close">{title}{used}</span>"#
    )
}

fn info(p: &Page, ifc: &Interface, dev: Option<&Link>, count: usize, modal: bool) -> String {
    let mut out = String::new();
    if ifc.state == State::Removed {
        return format!("<em>{}</em>", p.t("Interface is marked for deletion"));
    }
    if modal {
        field(
            &mut out,
            p,
            "Device",
            &dev.map_or_else(
                || format!("<em>{}</em>", p.t("Not present")),
                |d| escape(d.name),
            ),
        );
    } else {
        let Some(proto) = ifc.proto else {
            return format!(
                r#"<em>{}</em><br><a href="/cgi-bin/luci/admin/system/package-manager?query=luci-proto">{}</a>"#,
                p.t("Unsupported protocol type."),
                p.t("Install protocol extensions...")
            );
        };
        let title = p.t(proto.title());
        let label = if ifc.state == State::Dynamic {
            Some("Virtual dynamic interface")
        } else {
            ifc.alias().map(|_| "Alias Interface")
        };
        let desc = label.map_or_else(
            || title.clone(),
            |label| format!("{} ({title})", p.t(label)),
        );
        field(&mut out, p, "Protocol", &desc);
    }
    let stats = dev.filter(|_| count == 0 && ifc.state != State::Dynamic && ifc.alias().is_none());
    if let Some(d) = stats {
        field(&mut out, p, "Carrier", &d.carrier(p));
    }
    if count == 0
        && flag(ifc.status, "up")
        && let Some(seconds) = integer(ifc.status, "uptime").filter(|n| *n >= 0)
    {
        field(&mut out, p, "Uptime", &uptime(seconds));
    }
    if let Some(d) = stats {
        if let Some(mac) = d.mac() {
            field(&mut out, p, "MAC", &mac)
        }
        d.traffic(&mut out, p);
    }
    if count == 0 {
        for addr in array(ifc.status, "ipv4-address").iter().filter_map(cidr) {
            field(&mut out, p, "IPv4", &addr)
        }
        let v6 = array(ifc.status, "ipv6-address").iter().chain(
            array(ifc.status, "ipv6-prefix-assignment")
                .iter()
                .filter_map(|p| p.get("local-address")),
        );
        let mut seen = std::collections::BTreeSet::new();
        for addr in v6.filter_map(cidr) {
            if !seen.contains(&addr) {
                field(&mut out, p, "IPv6", &addr);
                seen.insert(addr);
            }
        }
        for addr in array(ifc.status, "ipv6-prefix").iter().filter_map(cidr) {
            field(&mut out, p, "IPv6-PD", &addr)
        }
    }
    if !modal {
        for (key, val, label) in [
            ("disabled", "1", "Interface disabled"),
            ("auto", "0", "Not started on boot"),
        ] {
            if text(ifc.row, key) == Some(val) {
                field(&mut out, p, "Information", &p.t(label));
            }
        }
    }
    for code in array(ifc.status, "errors")
        .iter()
        .filter_map(|e| text(e, "code"))
    {
        field(&mut out, p, "Error", &error(p, code));
    }
    if count != 0 {
        let _ = write!(
            out,
            r##"<a href="#" data-review>{}</a>"##,
            p.t("Interface has %d pending changes")
                .replace("%d", &count.to_string())
        );
    }
    out
}

pub(super) fn modal(p: &Page, live: &Live, cfg: &Rows, ifc: &Interface) -> String {
    let name = ifc.device();
    let dev = name.as_deref().map(|n| Link::read(n, live, cfg));
    let title = p.t(dev.as_ref().map_or("Not present", |d| d.title));
    let kind = dev.as_ref().map_or("ethernet", |d| d.icon);
    let suffix = if flag(ifc.status, "up") {
        ""
    } else {
        "_disabled"
    };
    let body = info(p, ifc, dev.as_ref(), 0, true);
    format!(
        r#"<img src="/luci-static/resources/icons/{kind}{suffix}.svg" title="{title}"><span>{body}</span>"#
    )
}

// The zone and name are properties of the session projection. Only
// initial rendering and a successful form readback replace them.
pub(super) fn heading(p: &Page, name: &str, zone: Option<&str>) -> String {
    let id = escape(name);
    let title = zone.map_or_else(
        || p.t("No zone assigned"),
        |zone| p.t("Part of zone %q").replace("%q", &escape(zone)),
    );
    let style = zone_style(zone.unwrap_or_default());
    let zone = zone.map_or_else(String::new, |_| format!("<small>{title}</small>"));
    format!(
        r#"<div class="ifacebox-head" style="{style}" title="{title}"><strong>{id}</strong>{zone}</div>"#
    )
}

// The logical interface can be up even when the kernel link is missing.
// An absent dump must not turn a configured row into a reported outage.
fn link_state(p: &Page, status: &Json) -> (&'static str, &'static str) {
    if flag(status, "pending") {
        return ("pending", p.label("Starting", "启动中"));
    }
    match reported(status.get("up")) {
        Some(true) => ("up", p.label("Up", "运行中")),
        Some(false) => ("down", p.label("Down", "未运行")),
        None => ("unknown", p.label("Unknown", "未知")),
    }
}

pub(super) fn summary(
    p: &Page,
    live: &Live,
    cfg: &Rows,
    ifc: &Interface,
    count: usize,
) -> (String, String) {
    let id = escape(ifc.name);
    let mut out =
        format!(r#"<div class="ifacebox-body" id="{id}-ifc-devices" data-network="{id}">"#);
    let name = ifc.device();
    let alias = ifc.alias();
    icon(
        &mut out,
        p,
        live,
        cfg,
        name.as_deref(),
        alias.is_some(),
        false,
    );
    let dev = name.as_deref().map(|n| Link::read(n, live, cfg));
    if let Some(d) = &dev {
        let ports = super::devices::ports(cfg, d.name, live);
        if !ports.is_empty() {
            out.push_str("<span> (");
            for port in ports {
                icon(&mut out, p, live, cfg, Some(port), false, false)
            }
            out.push_str(")</span>");
        }
    }
    let caption = if let Some(parent) = alias {
        p.t("Alias of \"%s\"").replace("%s", &escape(parent))
    } else {
        name.as_deref()
            .map_or_else(|| format!("<em>{}</em>", p.t("Not present")), escape)
    };
    let (state, label) = link_state(p, ifc.status);
    let _ = write!(
        out,
        r#"<small>{caption}</small><span data-link-state="{state}">{label}</span>"#
    );
    if let Some(families) = uplink_families(ifc.status) {
        let _ = write!(
            out,
            r#"<span class="net-uplink">{} {families}</span>"#,
            p.label("Upstream", "上游")
        );
    }
    out.push_str("</div>");
    (out, info(p, ifc, dev.as_ref(), count, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Theme, i18n::Catalog};
    use owrt_ubus::json::parse;

    #[test]
    fn missing_readings_do_not_masquerade_as_zero_traffic_or_a_down_link() {
        let page = Page {
            requested_path: super::super::PATH,
            lang: &Catalog::read(String::new()),
            theme: Theme::Auto,
            host: "router",
            recovery: false,
        };
        let mut link = Link {
            name: "wan",
            data: &Json::Null,
            icon: "ethernet",
            title: "Ethernet Adapter",
            up: None,
        };
        let mut html = String::new();
        link.traffic(&mut html, &page);
        assert_eq!(html.matches('—').count(), 2);
        assert!(!html.contains("0 B"));
        assert_eq!(link.carrier(&page), "Unknown");
        let data = parse(r#"{"link":{"carrier":false},"stats":{"rx_bytes":0,"rx_packets":0,"tx_bytes":-1,"tx_packets":4}}"#).unwrap();
        link.data = &data;
        html.clear();
        link.traffic(&mut html, &page);
        assert!(html.contains("0 B (0 Pkts.)") && html.contains("— (4 Pkts.)"));
        assert_eq!(link.carrier(&page), "Absent");
        assert_eq!(link_state(&page, &Json::Null).0, "unknown");
        assert_eq!(
            link_state(&page, &parse(r#"{"up":false,"pending":true}"#).unwrap()).0,
            "pending"
        );
    }

    #[test]
    fn decimal_traffic_is_not_an_iec_size() {
        for (n, expected) in [
            (1000, "1000 B"),
            (1001, "1.00 KB"),
            (1125, "1.13 KB"),
            (1000000, "1000.00 KB"),
            (1000001, "1.00 MB"),
        ] {
            assert_eq!(volume(n), expected);
        }
    }
}
