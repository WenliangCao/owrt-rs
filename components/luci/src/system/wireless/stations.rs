//! Submitted device names are never used as ubus object paths. Resolve
//! the current object from netifd and recheck the association on action.
use super::super::values;
use super::{
    Json, Page, Rows, Session, Status, display, escape, flag,
    state::{Network, Radio},
    string, text,
};
use crate::{
    bus::Bus,
    overview::{fetch, num, zone_style},
};
use std::fmt::Write as _;

fn host(hints: &Json, address: &str) -> String {
    let Some(row) = hints.get(address) else {
        return "?".into();
    };
    let first = |key, old| {
        values(row, key)
            .first()
            .copied()
            .or_else(|| values(row, old).first().copied())
    };
    let v4 = first("ipaddrs", "ipv4");
    let v6 = first("ip6addrs", "ipv6");
    if let Some(name) = text(row, "name").filter(|s| !s.is_empty()) {
        let ips = [v4, v6]
            .into_iter()
            .flatten()
            .map(escape)
            .collect::<Vec<_>>();
        if ips.is_empty() {
            return escape(name);
        }
        format!(
            r#"{} <span class="hide-xs">({})</span>"#,
            escape(name),
            ips.join(", ")
        )
    } else {
        escape(v4.or(v6).unwrap_or("?"))
    }
}

fn rate(p: &Page, r: &Json) -> String {
    let val = |k: &str| num(r, k).unwrap_or(0);
    let mut out = format!(
        "{}\u{a0}{}, {}\u{a0}{}",
        val("rate") as f64 / 1000.0,
        p.t("Mbit/s"),
        val("mhz"),
        p.t("MHz")
    );
    let mut add = |label: &str, key: &str, always: bool| {
        if always || val(key) != 0 {
            let _ = write!(out, ", {label}\u{a0}{}", val(key));
        }
    };
    let ht = flag(r, "ht");
    let vht = flag(r, "vht");
    if ht || vht {
        if vht {
            add("VHT-MCS", "mcs", true)
        }
        add("VHT-NSS", "nss", false);
        if ht {
            add("MCS", "mcs", true)
        }
    }
    if (ht || vht) && flag(r, "short_gi") {
        out += ", ";
        out += &p.t("Short GI").replace(' ', "\u{a0}");
    }
    for (mode, prefix, gi, dcm) in [
        ("he", "HE", "he_gi", "he_dcm"),
        ("eht", "EHT", "eht_gi", "eht_dcm"),
    ] {
        if flag(r, mode) {
            for (suffix, key) in [("MCS", "mcs"), ("NSS", "nss"), ("GI", gi), ("DCM", dcm)] {
                if key == "mcs" || val(key) != 0 {
                    let _ = write!(out, ", {prefix}-{suffix}\u{a0}{}", val(key));
                }
            }
        }
    }
    out
}

fn vlan_badge(v: &Json, firewall: &Rows) -> String {
    let Some(cfg) = v.get("config") else {
        return String::new();
    };
    let id = num(cfg, "vid").unwrap_or(0).to_string();
    let mut label = format!("vlan {id}");
    if let Some(name) = text(cfg, "name").filter(|n| !n.is_empty() && *n != id) {
        let _ = write!(label, " ({})", escape(name));
    }
    let zone = values(cfg, "network")
        .first()
        .and_then(|network| {
            firewall
                .iter()
                .filter(|(_, v)| {
                    text(v, ".type") == Some("zone") && values(v, "network").contains(network)
                })
                .filter_map(|(_, v)| text(v, "name"))
                .last()
        })
        .unwrap_or("");
    format!(
        r#"<div class="zonebadge" title="{label}" style="{}">{label}</div>"#,
        zone_style(zone)
    )
}

use super::super::check::wireless::mac as unicast;

fn object(net: &Network) -> Option<String> {
    let device = net.ifname.as_ref();
    if !net.up
        || device.is_empty()
        || device.len() > 15
        || !device
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return None;
    }
    Some(format!("hostapd.{device}"))
}

fn supported(bus: &mut Bus, object: &str) -> bool {
    bus.list(Some(object)).is_ok_and(|rows| {
        rows.iter().any(|entry| {
            entry.path == object
                && crate::gateway::signature(&entry.signature)
                    .is_some_and(|v| v.get("del_client").is_some())
        })
    })
}

fn associated(bus: &mut Bus, s: &Session, net: &Network) -> Vec<(Json, Option<Json>)> {
    let mut found = vec![];
    let mut query = |device: &str, vlan: Option<&Json>| {
        if let Ok(reply) = s.invoke(bus, "iwinfo", "assoclist", [("device", string(device))])
            && let Some(list) = reply.get("results").and_then(Json::as_array)
        {
            found.extend(
                list.iter()
                    .filter(|r| text(r, "mac").is_some_and(unicast))
                    .map(|r| (r.clone(), vlan.cloned())),
            );
        }
    };
    if let Some(vlans) = net.live.get("vlans").and_then(Json::as_array) {
        for v in vlans {
            if let Some(id) = text(v, "ifname") {
                query(id, Some(v))
            }
        }
    }
    query(&net.ifname, None);
    found
}

pub(super) fn disconnect(
    bus: &mut Bus,
    s: &Session,
    net: &Network,
    mac: &str,
) -> Result<(), Status> {
    let path = object(net).ok_or(Status::Bad)?;
    if !unicast(mac)
        || !supported(bus, &path)
        || !associated(bus, s, net)
            .iter()
            .any(|(row, _)| text(row, "mac") == Some(mac))
    {
        return Err(Status::Bad);
    }
    s.invoke(
        bus,
        &path,
        "del_client",
        [
            ("addr", string(mac)),
            ("deauth", Json::Bool(true)),
            ("reason", Json::Int(5)),
            ("ban_time", Json::Int(60000)),
        ],
    )
    .map_err(Status::Ubus)?;
    Ok(())
}

pub(super) fn table(
    p: &Page,
    bus: &mut Bus,
    s: &Session,
    radios: &[Radio],
    firewall: &Rows,
    write: bool,
) -> String {
    let mut body = String::new();
    let headings = [
        "Network",
        "MAC address",
        "Host",
        "Signal / Noise",
        "RX Rate / TX Rate",
    ]
    .map(|key| p.t(key));
    let [network, address, hostname, levels, rate_label] = &headings;
    let mut ordinal = 0;
    let mut actions = false;
    let mut hints = None;
    for radio in radios {
        for net in &radio.nets {
            if !net.up {
                continue;
            }
            let stations = associated(bus, s, net);
            if stations.is_empty() {
                continue;
            }
            let names = hints.get_or_insert_with(|| fetch(bus, s, "luci-rpc", "getHostHints"));
            let can_disconnect = object(net).is_some_and(|o| supported(bus, &o));
            actions |= can_disconnect;
            for (row, vlan) in stations {
                let mac = text(&row, "mac").unwrap_or_default();
                let read = |k| num(&row, k).unwrap_or(0);
                let rx = read("signal");
                let meter = display::signal(
                    p,
                    ((rx as f64 + 110.0) / 70.0 * 100.0).min(100.0).floor() as i64,
                    rx,
                    read("noise"),
                    "",
                    false,
                );
                let tag = vlan
                    .as_ref()
                    .map(|v| vlan_badge(v, firewall))
                    .unwrap_or_default();
                let iface = escape(&net.ifname);
                let ssid = escape(net.ssid().unwrap_or(""));
                let title = escape(&format!(
                    "{} Wireless Controller ({})",
                    radio.title(),
                    radio.id
                ));
                let short = text(net.info(), "ssid")
                    .filter(|v| !v.is_empty())
                    .or_else(|| text(net.cfg, "ssid"))
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| net.bssid());
                let badge = format!(
                    r#"<span class="ifacebadge" data-ifname="{iface}" data-ssid="{ssid}">{tag}<img src="/luci-static/resources/icons/wifi.svg" title="{title}"><span> {} "{}" <small>({iface})</small></span></span>"#,
                    p.t(net.display_mode()),
                    escape(short)
                );
                let mut action = "-".to_owned();
                if can_disconnect {
                    let disabled = if write { "" } else { " disabled" };
                    action = format!(
                        r#"<button class="cbi-button cbi-button-remove" data-op="disconnect" data-sid="{}" data-address="{mac}"{disabled}>{}</button>"#,
                        escape(net.id),
                        p.t("Disconnect")
                    );
                }
                let rates = |key| rate(p, row.get(key).unwrap_or(&Json::Null));
                let style = 1 + ordinal % 2;
                ordinal += 1;
                let _ = write!(
                    body,
                    r#"<tr class="tr cbi-rowstyle-{style}"><td class="td nowrap" data-title="{network}">{badge}</td><td class="td hide-xs" data-title="{address}">{mac}</td><td class="td" data-title="{hostname}">{}</td><td class="td" data-title="{levels}">{meter}</td><td class="td" data-title="{rate_label}"><span><span>{}</span><br><span>{}</span></span></td><td class="td">{action}</td></tr>"#,
                    host(names, mac),
                    rates("rx"),
                    rates("tx")
                );
            }
        }
    }
    let mut table = String::from(r#"<tr class="tr table-titles">"#);
    let sortable = if body.is_empty() {
        ""
    } else {
        r#" data-sortable-row="true""#
    };
    for (title, class) in headings
        .into_iter()
        .zip([" nowrap", " hide-xs", "", "", ""])
    {
        let _ = write!(table, r#"<th class="th{class}"{sortable}>{title}</th>"#);
    }
    if actions {
        let _ = write!(
            table,
            r#"<th class="th cbi-section-actions"{sortable}></th>"#
        );
    }
    table += "</tr>";
    if body.is_empty() {
        let _ = write!(
            table,
            r#"<tr class="tr placeholder"><td class="td nowrap"><em>{}</em></td></tr>"#,
            p.t("No information available")
        );
    } else {
        table += &body
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_individual_addresses_only() {
        for good in ["02:00:00:00:00:09", "a2:01:02:03:04:05"] {
            assert!(unicast(good))
        }
        for bad in [
            "",
            "02::",
            "ff:ff:ff:ff:ff:ff",
            "00:00:00:00:00:00",
            "01:00:00:00:00:09",
            "02:00:00:00:00:0g",
            "中:00:00:00:00:0",
        ] {
            assert!(!unicast(bad))
        }
    }
}
