//! An authenticated request snapshot shared by the status sections.
//! The browser owns presentation and events, not privileged device I/O.

mod dashboard;
pub(crate) mod devices;
mod dsl;
mod leases;
mod network;
mod peers;
mod ports;
mod traffic;
pub(crate) use ports::{zone_background, zone_style};
pub(crate) mod upgrades;
pub use leases::reserve;
pub(crate) use network::{Snapshot as Network, natural};

use crate::bus::{Call, string};
use crate::page::{Page, escape};
use crate::session::Session;
use owrt_ubus::json::Json;
use std::fmt::Write as _;

pub fn fetch(bus: &mut impl Call, s: &Session, obj: &str, method: &str) -> Json {
    s.invoke(bus, obj, method, []).unwrap_or(Json::Null)
}

fn field<'a>(value: &'a Json, key: &str) -> &'a str {
    value.get(key).and_then(Json::as_str).unwrap_or_default()
}

fn rows<'a>(value: &'a Json, key: &str) -> &'a [Json] {
    value.get(key).and_then(Json::as_array).unwrap_or_default()
}

fn members(v: &Json) -> &[(String, Json)] {
    match v {
        Json::Object(items) => items,
        _ => &[],
    }
}

fn strings<'a>(value: &'a Json, key: &str) -> Vec<&'a str> {
    match value.get(key) {
        Some(Json::Array(v)) => v.iter().filter_map(Json::as_str).collect(),
        Some(Json::Str(s)) => s.split_ascii_whitespace().collect(),
        _ => vec![],
    }
}

fn config(bus: &mut impl Call, s: &Session, name: &str) -> Json {
    s.invoke(bus, "uci", "get", [("config", string(name))])
        .ok()
        .and_then(|j| j.get("values").cloned())
        .unwrap_or(Json::Null)
}

fn feature(features: &Json, key: &str) -> bool {
    matches!(features.get(key), Some(Json::Bool(true) | Json::Object(_)))
}

pub(crate) fn num(data: &Json, key: &str) -> Option<i64> {
    match data.get(key) {
        Some(Json::Int(n)) => Some(*n),
        _ => None,
    }
}

fn value(data: &Json, key: &str) -> String {
    escape(data.get(key).and_then(Json::as_str).unwrap_or("?"))
}

use crate::html::uptime;

pub(crate) fn size(n: i64) -> String {
    units(n, 2, false)
}

fn units(n: i64, precision: usize, packet: bool) -> String {
    let (base, unit_name, suffixes) = if packet {
        (1000., "Pkts.", ["k", "M", "G", "T", "P", "E"])
    } else {
        (1024., "B", ["Ki", "Mi", "Gi", "Ti", "Pi", "Ei"])
    };
    let mut value = n as f64;
    let mut unit = "";
    for suffix in suffixes {
        if value <= base {
            break;
        }
        value /= base;
        unit = suffix;
    }
    if unit.is_empty() {
        format!("{n} {unit_name}")
    } else {
        format!("{value:.precision$} {unit}{unit_name}")
    }
}

fn progress(used: Option<i64>, total: Option<i64>) -> String {
    let (Some(used), Some(total)) = (used, total.filter(|n| *n > 0)) else {
        return "?".to_owned();
    };
    let percent = (100.0 / total as f64 * used as f64).floor() as i64;
    format!(
        r#"<div class="cbi-progressbar" title="{} / {} ({percent}%)"><div style="width:{percent}.00%"></div></div>"#,
        size(used),
        size(total)
    )
}

pub(crate) fn item(out: &mut String, label: &str, html: &str) {
    let _ = write!(
        out,
        r#"<span class="nowrap"><strong>{label}: </strong>{html}</span>"#
    );
}

fn section(page: &Page<'_>, out: &mut String, title: &str, body: &str) {
    heading(page, out, title, "", body);
}

fn section_id(page: &Page<'_>, out: &mut String, title: &str, id: &str, body: &str) {
    let marker = format!(r#" id="{id}""#);
    heading(page, out, title, &marker, body);
}

fn heading(page: &Page<'_>, out: &mut String, title: &str, marker: &str, body: &str) {
    let title = page.t(title);
    let hide = page.t("Hide");
    let show = page.t("Show");
    let _ = write!(
        out,
        r#"<div class="cbi-section fade-in" data-section="{title}"{marker}><div class="cbi-title"><h3 style="display: flex; justify-content: space-between">{title}<span class="label" style="display: flex; align-items: center; justify-content: center; min-width: 4em" data-style="inactive" data-indicator="poll-status" data-clickable="true" data-hide="{hide}" data-show="{show}">{hide}</span></h3></div><div>{body}</div></div>"#
    );
}

// The initial load determines whether an optional include exists, even
// when localStorage says it is folded. Later polls may skip its loader.
// The translated title remains the upstream preference key, not a URL.
#[derive(Clone, Copy)]
enum Include {
    Dsl,
    Wireless,
}

impl Include {
    fn append(
        self,
        page: &Page,
        out: &mut String,
        skip: Option<&str>,
        load: impl FnOnce() -> Option<String>,
    ) {
        let (key, title, marker) = match self {
            Self::Dsl => ("dsl", "DSL", r#" data-panel="dsl""#),
            Self::Wireless => ("wifi", "Wireless", r#" data-panel="wifi""#),
        };
        if skip == Some(key) || skip == Some("both") {
            // Preserve the header and position; the user can expand it
            // while the request is in flight. Never return a stale body.
            heading(page, out, title, marker, "");
        } else if let Some(body) = load() {
            heading(page, out, title, marker, &body);
        }
    }
}

fn table(page: &Page<'_>, rows: &[(&str, String)]) -> String {
    let mut out = String::from(r#"<table class="table">"#);
    for (name, html) in rows {
        let _ = write!(
            out,
            r#"<tr class="tr"><td class="td left" width="33%">{}</td><td class="td left">{html}</td></tr>"#,
            page.t(name)
        );
    }
    out.push_str("</table>");
    out
}

fn panel(page: &Page<'_>, out: &mut String, title: &str, rows: &[(&str, String)]) {
    section(page, out, title, &table(page, rows));
}

pub fn clock_attributes(bus: &mut impl Call, session: &Session, default_zone: &str) -> String {
    let system = config(bus, session, "system");
    let core = match &system {
        Json::Object(list) => list
            .iter()
            .find(|(_, s)| s.get(".type").and_then(Json::as_str) == Some("system"))
            .map(|(_, s)| s),
        _ => None,
    };
    time_options(core, default_zone)
}

pub fn time_options(core: Option<&Json>, default_zone: &str) -> String {
    let option = |name| core.and_then(|s| s.get(name)).and_then(Json::as_str);
    let zone = escape(&option("zonename").unwrap_or(default_zone).replace(' ', "_"));
    let style = if option("clock_timestyle").unwrap_or("0") == "0" {
        "long"
    } else {
        "full"
    };
    let hour = option("clock_hourcycle")
        .filter(|s| matches!(*s, "h11" | "h12" | "h23" | "h24"))
        .unwrap_or("");
    format!(r#"data-zone="{zone}" data-hour="{hour}" data-style="{style}""#)
}

/// An alternate projection of the permitted status route. Keep the topology
/// DOM, port/lease lookup and client search out of normal dashboard polls.
pub fn network_map(page: &Page<'_>, bus: &mut impl Call, session: &Session) -> String {
    let features = fetch(bus, session, "luci", "getFeatures");
    let ports = if feature(&features, "swconfig") {
        Vec::new()
    } else {
        let net = network::Snapshot::read(bus, session);
        ports::summary(bus, session, &net)
    };
    let clients = if feature(&features, "dnsmasq") || feature(&features, "odhcpd") {
        leases::summary(bus, session)
    } else {
        leases::Summary::default()
    };
    format!(
        r#"<div id="view" data-overview data-network-map>{}</div>"#,
        peers::render(page, &ports, &clients)
    )
}

pub fn render(
    page: &Page<'_>,
    bus: &mut crate::bus::Bus,
    session: &Session,
    board: &Json,
    version: &Json,
    writable: bool,
    bandwidth: bool,
    skip: Option<&str>,
) -> String {
    let mut sections = String::new();
    let info = fetch(bus, session, "system", "info");

    let clock = fetch(bus, session, "luci", "getUnixtime");
    let board = if session.permits(bus, "system", "board") {
        board
    } else {
        &Json::Null
    };
    let release = board.get("release").unwrap_or(&Json::Null);
    let attributes = clock_attributes(bus, session, "UTC");
    let time = num(&clock, "result").map_or_else(
        || "?".to_owned(),
        |time| format!(r#"<time data-clock="{time}" {attributes}>?</time>"#),
    );
    let up = num(&info, "uptime")
        .filter(|u| *u > 0)
        .map_or_else(|| "?".to_owned(), uptime);
    let load = info
        .get("load")
        .and_then(Json::as_array)
        .filter(|a| a.len() >= 3)
        .map_or_else(
            || "?".into(),
            |a| {
                a[..3]
                    .iter()
                    .map(|n| match n {
                        Json::Int(v) => format!("{:.2}", *v as f64 / 65535.0),
                        _ => "?".into(),
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        );
    let firmware = format!(
        "{} / {} {}",
        value(release, "description"),
        value(version, "branch"),
        value(version, "revision")
    );
    section_id(
        page,
        &mut sections,
        "System",
        "system-status",
        &table(
            page,
            &[
                ("Hostname", value(board, "hostname")),
                ("Model", value(board, "model")),
                ("Architecture", value(board, "system")),
                ("Target Platform", value(release, "target")),
                ("Firmware Version", firmware),
                ("Kernel Version", value(board, "kernel")),
                ("Local Time", time),
                ("Uptime", up),
                ("Load Average", load),
            ],
        ),
    );
    let memory = info.get("memory").unwrap_or(&Json::Null);
    let swap = info.get("swap").unwrap_or(&Json::Null);
    let total = num(memory, "total");
    let free = num(memory, "free");
    let available = num(memory, "available")
        .filter(|n| *n > 0)
        .or_else(|| free?.checked_add(num(memory, "buffered")?));
    let used = total
        .zip(free)
        .and_then(|(total, free)| total.checked_sub(free));
    let mut memory_rows = vec![
        ("Total Available", progress(available, total)),
        ("Used", progress(used, total)),
    ];
    for (k, name) in [("buffered", "Buffered"), ("cached", "Cached")] {
        if let Some(value) = num(memory, k).filter(|n| *n > 0) {
            memory_rows.push((name, progress(Some(value), total)));
        }
    }
    if num(swap, "total").is_some_and(|v| v > 0) {
        memory_rows.push(("Swap free", progress(num(swap, "free"), num(swap, "total"))));
    }
    panel(page, &mut sections, "Memory", &memory_rows);
    let storage = |key: &str| {
        let stats = info.get(key).unwrap_or(&Json::Null);
        let bytes = |name| num(stats, name).and_then(|n| n.checked_mul(1024));
        progress(bytes("used"), bytes("total"))
    };
    let mut storage_rows = vec![
        ("Disk space".to_owned(), storage("root")),
        ("Temp space".to_owned(), storage("tmp")),
    ];
    let mounts = fetch(bus, session, "luci", "getMountPoints");
    for mount in rows(&mounts, "result") {
        let path = field(mount, "mount");
        if matches!(path, "" | "/rom" | "/tmp" | "/dev" | "/overlay" | "/") {
            continue;
        }
        let label = format!("{} ({path})", field(mount, "device"));
        if storage_rows.iter().any(|(k, _)| k == &label) {
            continue;
        }
        let size = num(mount, "size");
        let used = size
            .zip(num(mount, "free"))
            .and_then(|(n, f)| n.checked_sub(f));
        storage_rows.push((label, progress(used, size)));
    }
    let storage_rows: Vec<_> = storage_rows
        .iter()
        .map(|(k, v)| (k.as_str(), v.clone()))
        .collect();
    panel(page, &mut sections, "Storage", &storage_rows);
    let features = fetch(bus, session, "luci", "getFeatures");
    let net = network::Snapshot::read(bus, session);
    let port_section = !feature(&features, "swconfig");
    let ports = if port_section {
        let ports = ports::render(page, bus, session, &net);
        section_id(
            page,
            &mut sections,
            "Port status",
            "port-status",
            &ports.html,
        );
        ports.ports
    } else {
        Vec::new()
    };
    let body = network::render(page, bus, session, &net);
    section_id(page, &mut sections, "Network", "network-status", &body);
    let mut hints = None;
    let lease_section = feature(&features, "dnsmasq") || feature(&features, "odhcpd");
    let leases_summary = if lease_section {
        let (body, summary) = leases::render(page, bus, session, &features, writable, &mut hints);
        section_id(page, &mut sections, "DHCP Leases", "dhcp-leases", &body);
        summary
    } else {
        leases::Summary::default()
    };
    Include::Dsl.append(page, &mut sections, skip, || {
        dsl::render(page, bus, session)
    });
    let traffic_snapshot = traffic::collect(&net);
    let opening = dashboard::start(
        page,
        board,
        &info,
        &net,
        &ports,
        &leases_summary,
        &traffic_snapshot,
        bandwidth,
        port_section,
        lease_section,
    );
    Include::Wireless.append(page, &mut sections, skip, || {
        crate::system::wireless::overview::render(page, bus, session, &features, net, hints)
    });
    let mut out = format!(
        r#"<h2 name="content" class="hl-page-title">{}</h2><div id="view" data-overview data-collecting="{}">"#,
        page.t("Status"),
        page.t("Collecting data...")
    );
    out.push_str(&opening);
    out.push_str(&sections);
    out.push_str("</div></div>");
    out.push_str("</div>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folded_includes_retain_the_header_without_reading_the_device() {
        let page = Page {
            requested_path: "admin/status/overview",
            lang: &crate::i18n::Catalog::read(String::new()),
            theme: crate::config::Theme::Auto,
            host: "router",
            recovery: false,
        };
        for (skip, expected) in [
            (None, ["line", "station"].as_slice()),
            (Some("dsl"), &["station"]),
            (Some("wifi"), &["line"]),
            (Some("both"), &[]),
            (Some("unrecognized"), &["line", "station"]),
        ] {
            let mut html = String::new();
            let mut calls = Vec::new();
            for (panel, source) in [(Include::Dsl, "line"), (Include::Wireless, "station")] {
                panel.append(&page, &mut html, skip, || {
                    calls.push(source);
                    Some(format!("<b>{source}</b>"))
                });
            }
            assert_eq!(calls, expected);
            assert!(html.contains(r#"data-section="DSL" data-panel="dsl""#));
            assert!(html.contains(r#"data-section="Wireless" data-panel="wifi""#));
            for name in ["line", "station"] {
                assert_eq!(
                    html.contains(&format!("<b>{name}</b>")),
                    expected.contains(&name)
                );
            }
        }
        let mut absent = String::new();
        Include::Dsl.append(&page, &mut absent, None, || None);
        Include::Wireless.append(&page, &mut absent, None, || None);
        assert!(absent.is_empty());
    }

    #[test]
    fn exact_power_units_and_day_boundary() {
        assert_eq!(size(1024), "1024 B");
        assert_eq!(size(1024 * 1024), "1024.00 KiB");
        assert_eq!(uptime(86400), "1d 0h 0m 0s");
        assert_eq!(uptime(86399), "23h 59m 59s");
    }
}
