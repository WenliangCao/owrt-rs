//! Page-local rendering of logical networks and actual kernel links.
//! Data stays in the CGI: a poll must not disclose PPP configuration or
//! transmit the full interface dump when only status labels are visible.
use super::super::flag;
use super::{
    Page, Rows, escape,
    state::{Interface, Live, State},
    text,
};
use crate::{html::uptime, overview::zone_style};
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
    up: bool,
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
        let up = data
            .get("flags")
            .and_then(|f| f.get("up"))
            .map_or(icon == "alias", |v| matches!(v, Json::Bool(true)));
        Self {
            name,
            data,
            icon,
            title,
            up,
        }
    }
    fn mac(&self) -> Option<String> {
        text(self.data, "mac")
            .filter(|addr| !addr.is_empty())
            .map(|addr| escape(&addr.to_ascii_uppercase()))
    }
    fn carrier(&self) -> bool {
        self.data
            .get("link")
            .is_some_and(|link| flag(link, "carrier"))
    }
    fn traffic(&self, out: &mut String, p: &Page) {
        let stats = self.data.get("stats").unwrap_or(&Json::Null);
        for (label, bytes, packets) in [
            ("RX", "rx_bytes", "rx_packets"),
            ("TX", "tx_bytes", "tx_packets"),
        ] {
            field(
                out,
                p,
                label,
                &format!(
                    "{} ({} {})",
                    volume(integer(stats, bytes).unwrap_or(0)),
                    integer(stats, packets).unwrap_or(0),
                    p.t("Pkts.")
                ),
            );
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
    let up = dev.as_ref().is_some_and(|d| d.up);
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
    field(out, p, "Connected", &p.t(if up { "yes" } else { "no" }));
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
    let suffix = if link.up && !absent { "" } else { "_disabled" };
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
        field(
            &mut out,
            p,
            "Carrier",
            &p.t(if d.carrier() { "Present" } else { "Absent" }),
        );
    }
    if count == 0 && flag(ifc.status, "up") {
        field(
            &mut out,
            p,
            "Uptime",
            &uptime(integer(ifc.status, "uptime").unwrap_or(0)),
        );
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
    format!(
        r#"<div class="ifacebox-head" style="{style}" title="{title}"><strong>{id}</strong></div>"#
    )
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
        let ports = super::devices::ports(cfg, d.name, d.data);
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
    let _ = write!(out, "<br><small>{caption}</small></div>");
    (out, info(p, ifc, dev.as_ref(), count, false))
}

#[cfg(test)]
mod tests {
    use super::*;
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
