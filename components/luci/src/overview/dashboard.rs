//! Presentation of the same authenticated overview snapshot. The rail links
//! to the detailed sections below; it does not add data collection or actions.

use super::leases::{Client, Summary as Leases};
use super::ports::PortSummary;
use super::traffic::{Scope, Snapshot as Traffic};
use super::{Json, Network, Page, escape, field, num, size, uptime};
use std::fmt::Write as _;

fn host(board: &Json, page: &Page<'_>) -> String {
    let host = field(board, "hostname");
    if host.is_empty() {
        page.host.to_owned()
    } else {
        host.to_owned()
    }
}

fn model(board: &Json) -> String {
    let model = field(board, "model");
    if model.is_empty() {
        "-".into()
    } else {
        model.into()
    }
}

fn speed(page: &Page<'_>, port: &PortSummary) -> String {
    let Some(speed) = port.speed else {
        return if port.carrier {
            page.label("Connected", "已连接").into()
        } else {
            page.label("No link", "无链路").into()
        };
    };
    match speed {
        ..1000 => format!("{speed} Mbit/s"),
        1000 => "1 GbE".into(),
        1001..1_000_000 => format!("{} GbE", speed as f64 / 1000.),
        1_000_000..1_000_000_000 => format!("{} TbE", speed as f64 / 1e6),
        _ => format!("{} PbE", speed as f64 / 1e9),
    }
}

fn scope(scope: Scope) -> &'static str {
    match scope {
        Scope::Wan => "wan",
        Scope::Ports => "ports",
        Scope::None => "none",
    }
}

fn memory_values(info: &Json) -> Option<(i64, i64)> {
    let memory = info.get("memory")?;
    let total = num(memory, "total")?;
    let free = num(memory, "free")?;
    let used = total.checked_sub(free)?;
    (total > 0 && used >= 0).then_some((used, total))
}

fn memory_text(info: &Json) -> String {
    memory_values(info).map_or_else(
        || "?".into(),
        |(used, total)| format!("{} / {}", size(used), size(total)),
    )
}

fn root_values(info: &Json) -> Option<(i64, i64)> {
    let root = info.get("root")?;
    let used = num(root, "used")?.checked_mul(1024)?;
    let total = num(root, "total")?.checked_mul(1024)?;
    (total > 0 && used >= 0).then_some((used, total))
}

fn storage_text(info: &Json) -> String {
    root_values(info).map_or_else(
        || "?".into(),
        |(used, total)| format!("{} / {}", size(used), size(total)),
    )
}

fn load_text(info: &Json) -> String {
    info.get("load")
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
        )
}

fn uptime_text(info: &Json) -> String {
    num(info, "uptime")
        .filter(|u| *u > 0)
        .map_or_else(|| "?".into(), uptime)
}

fn percent(used: i64, total: i64) -> i64 {
    if total <= 0 {
        0
    } else {
        ((used as f64 / total as f64) * 100.0)
            .clamp(0.0, 100.0)
            .round() as i64
    }
}

fn meter(label: &str, used: i64, total: i64) -> String {
    let percent = percent(used, total);
    let amount = format!("{} / {}", size(used), size(total));
    format!(
        r#"<div class="hl-meter-row"><div class="hl-meter-label"><span>{}</span><strong>{percent}%</strong></div><div class="hl-meter" role="progressbar" aria-label="{}" aria-valuenow="{percent}" aria-valuemin="0" aria-valuemax="100"><span style="width:{percent}%"></span></div><small>{}</small></div>"#,
        escape(label),
        escape(label),
        escape(&amount),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct InterfaceSummary {
    name: String,
    device: String,
    proto: String,
    address: String,
    up: Option<bool>,
}

fn first_address(row: &Json) -> String {
    if let Some(entry) = row
        .get("ipv4-address")
        .and_then(Json::as_array)
        .and_then(|a| a.first())
    {
        let address = field(entry, "address");
        if !address.is_empty() {
            return match num(entry, "mask") {
                Some(mask) if (0..=32).contains(&mask) => format!("{address}/{mask}"),
                _ => address.to_owned(),
            };
        }
    }
    if let Some(entry) = row
        .get("ipv6-address")
        .and_then(Json::as_array)
        .and_then(|a| a.first())
    {
        let address = field(entry, "address");
        if !address.is_empty() {
            return match num(entry, "mask") {
                Some(mask) if (0..=128).contains(&mask) => format!("{address}/{mask}"),
                _ => address.to_owned(),
            };
        }
    }
    "—".into()
}

fn address_host(address: &str) -> &str {
    address.split_once('/').map_or(address, |(host, _)| host)
}

fn interface_summaries(net: &Network) -> Vec<InterfaceSummary> {
    let mut result = Vec::new();
    for (name, row) in net.states() {
        if matches!(name, "" | "loopback" | "lo") {
            continue;
        }
        let up = match row.get("up") {
            Some(Json::Bool(value)) => Some(*value),
            _ => None,
        };
        let device = ["l3_device", "device"]
            .into_iter()
            .map(|key| field(row, key))
            .find(|value| !value.is_empty())
            .unwrap_or_default()
            .to_owned();
        result.push(InterfaceSummary {
            name: name.to_owned(),
            device,
            proto: field(row, "proto").to_owned(),
            address: first_address(row),
            up,
        });
    }
    result
}

fn network_state(interfaces: &[InterfaceSummary]) -> &'static str {
    let up = interfaces
        .iter()
        .filter(|item| item.up == Some(true))
        .count();
    let down = interfaces
        .iter()
        .filter(|item| item.up == Some(false))
        .count();
    match (up, down) {
        (0, 0) => "unknown",
        (_, 0) => "up",
        (0, _) => "down",
        _ => "partial",
    }
}

fn network_state_label(page: &Page<'_>, state: &str) -> String {
    match state {
        "up" => page.label("Interfaces up", "接口运行").into(),
        "partial" => page.label("Some interfaces up", "部分接口运行").into(),
        "down" => page.label("Interfaces down", "接口未运行").into(),
        _ => page.label("State unknown", "接口状态未知").into(),
    }
}

fn interface_state(page: &Page<'_>, up: Option<bool>) -> (&'static str, &'static str) {
    match up {
        Some(true) => (page.label("Up", "运行中"), "up"),
        Some(false) => (page.label("Down", "未运行"), "down"),
        None => (page.label("Unknown", "未知"), "unknown"),
    }
}

fn glyph(kind: &str) -> &'static str {
    match kind {
        "port" => {
            r#"<svg aria-hidden="true" viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="4" width="12" height="8" rx="1.5"/><path d="M4 7h1M7 7h1M10 7h2"/></svg>"#
        }
        "interface" => {
            r#"<svg aria-hidden="true" viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 5h10M3 11h10M5 3v4M11 9v4"/></svg>"#
        }
        "client" => {
            r#"<svg aria-hidden="true" viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="6" r="2"/><path d="M2.5 13c.4-2 1.7-3 3.5-3s3.1 1 3.5 3M11 5a2 2 0 0 1 0 4M11.5 11c1.2.3 1.9 1 2.2 2"/></svg>"#
        }
        _ => {
            r#"<svg aria-hidden="true" viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="2" width="10" height="12" rx="1.5"/><path d="M5.5 5h5M5.5 8h5M5.5 11h3"/></svg>"#
        }
    }
}

fn device_art(page: &Page<'_>, model: &str, ports: &[PortSummary]) -> String {
    let model_label = if model == "-" {
        page.label("Network device", "网络设备").to_owned()
    } else {
        format!(
            "{} {}",
            page.label("Network device", "网络设备"),
            escape(model)
        )
    };
    let is_ax = model.to_ascii_lowercase().contains("ax3000t");
    let class = if is_ax {
        "hl-device-ax3000t"
    } else {
        "hl-device-generic"
    };
    let mut out =
        format!(r#"<div class="hl-device-art {class}" role="img" aria-label="{model_label}">"#);
    if is_ax {
        out.push_str(
            r#"<div class="hl-device-antennas" aria-hidden="true"><span></span><span></span><span></span><span></span></div>"#,
        );
    }
    out.push_str(r#"<div class="hl-device-chassis">"#);
    if ports.is_empty() {
        let _ = write!(
            out,
            r#"<span class="hl-device-placeholder">{}</span>"#,
            page.label("No port data", "未上报端口")
        );
    } else {
        out.push_str(r#"<div class="hl-device-ports">"#);
        for port in ports {
            let state = if port.carrier { "up" } else { "down" };
            let name = escape(&port.name);
            let _ = write!(
                out,
                r#"<span class="hl-device-port {state}" title="{name}"></span>"#
            );
        }
        out.push_str("</div>");
    }
    out.push_str("</div></div>");
    out
}

fn client_name(page: &Page<'_>, client: &Client) -> String {
    if client.name == "-" || client.name.is_empty() {
        page.t("Unknown client")
    } else {
        escape(&client.name)
    }
}

fn client_address(client: &Client) -> String {
    if !client.address.is_empty() && !client.address.eq_ignore_ascii_case(&client.name) {
        escape(&client.address)
    } else if !client.mac.is_empty() && !client.mac.eq_ignore_ascii_case(&client.name) {
        escape(&client.mac)
    } else if !client.interface.is_empty() {
        escape(&client.interface)
    } else {
        "—".into()
    }
}

fn rail_client(page: &Page<'_>, client: &Client) -> String {
    let name = client_name(page, client);
    let address = client_address(client);
    let family = escape(client.family);
    let meta = format!("{address} · {family}");
    format!(
        r#"<li class="hl-rail-client"><span class="hl-client-avatar" aria-hidden="true"></span><span class="hl-rail-client-copy"><strong title="{name}">{name}</strong><small title="{meta}">{meta}</small></span></li>"#
    )
}

fn client_card(page: &Page<'_>, client: &Client) -> String {
    let name = client_name(page, client);
    let address = client_address(client);
    let family = escape(client.family);
    format!(
        r#"<li class="hl-client-card"><span class="hl-client-avatar" aria-hidden="true"></span><strong title="{name}">{name}</strong><span class="hl-client-meta"><small title="{address}">{address}</small><span class="hl-client-badge">{family}</span></span></li>"#
    )
}

// Both layouts render the same four captions, icons and observed values.
type Counts = [(&'static str, String, String); 4];

fn counts(
    page: &Page<'_>,
    ports: &[PortSummary],
    interfaces: &[InterfaceSummary],
    leases: Option<&Leases>,
) -> Counts {
    let up = ports.iter().filter(|port| port.carrier).count();
    let ports = if ports.is_empty() {
        "—".to_owned()
    } else {
        format!("{up}/{}", ports.len())
    };
    let interfaces = if interfaces.is_empty() {
        "—".to_owned()
    } else {
        interfaces.len().to_string()
    };
    let (clients, leases) = match leases {
        Some(data) => (data.clients.to_string(), (data.v4 + data.v6).to_string()),
        None => ("—".to_owned(), "—".to_owned()),
    };
    [
        ("port", ports, page.t("Ports")),
        ("interface", interfaces, page.t("Interfaces")),
        ("client", clients, page.t("Clients")),
        ("lease", leases, page.t("Leases")),
    ]
}

fn rail(
    page: &Page<'_>,
    board: &Json,
    info: &Json,
    ports: Option<&[PortSummary]>,
    leases: Option<&Leases>,
    counts: &Counts,
) -> String {
    let host = host(board, page);
    let model = model(board);
    let port_section = ports.is_some();
    let ports = ports.unwrap_or_default();
    let memory = memory_text(info);
    let storage = storage_text(info);
    let load = load_text(info);
    let uptime_text = uptime_text(info);

    let mut out = format!(
        r#"<aside class="hl-device-rail" aria-label="{}">"#,
        page.t("Device overview")
    );
    out.push_str(&device_art(page, &model, ports));
    let _ = write!(
        out,
        r#"<div class="hl-rail-host"><h3>{}</h3><p>{}</p></div><div class="hl-rail-uptime"><span>{}</span><strong>{}</strong></div>"#,
        escape(&host),
        escape(&model),
        page.label("Uptime", "运行时间"),
        escape(&uptime_text),
    );
    out.push_str(r#"<div class="hl-rail-kpis">"#);
    for (_, value, label) in counts {
        let _ = write!(
            out,
            r#"<div><strong>{}</strong><span>{}</span></div>"#,
            escape(value),
            label,
        );
    }
    out.push_str(r#"</div><dl class="hl-rail-facts">"#);
    let facts = [
        (page.label("Memory", "内存").to_owned(), escape(&memory)),
        (page.label("Storage", "存储").to_owned(), escape(&storage)),
        (
            page.label("Load Average", "平均负载").to_owned(),
            escape(&load),
        ),
    ];
    for (label, value) in facts {
        let _ = write!(out, r#"<div><dt>{}</dt><dd>{}</dd></div>"#, label, value,);
    }
    out.push_str("</dl>");

    let _ = write!(
        out,
        r#"<section class="hl-rail-block"><header><h3>{}</h3>"#,
        page.t("Ports")
    );
    if port_section {
        let _ = write!(out, r##"<a href="#port-status">{}</a>"##, page.t("Details"));
    }
    out.push_str(r#"</header><div class="hl-port-list">"#);
    if ports.is_empty() {
        let _ = write!(
            out,
            r#"<p class="hl-empty">{}</p>"#,
            page.t("No physical ports reported")
        );
    } else {
        for port in ports {
            let state = if port.carrier { "up" } else { "down" };
            let detail = port
                .zones
                .first()
                .or_else(|| port.networks.first())
                .map_or_else(
                    || escape(page.label("No reported network", "未上报网络")),
                    |value| escape(value),
                );
            let speed_text = escape(&speed(page, port));
            let port_name = escape(&port.name);
            let inner = format!(
                r#"<span class="hl-port-dot {state}" aria-hidden="true"></span><span class="hl-port-copy"><strong title="{port_name}">{port_name}</strong><small title="{detail}">{detail}</small></span><span class="hl-port-speed">{speed_text}</span>"#
            );
            if port_section {
                let _ = write!(
                    out,
                    r##"<a class="hl-port-row" href="#port-status">{inner}</a>"##
                );
            } else {
                let _ = write!(out, r#"<div class="hl-port-row">{inner}</div>"#);
            }
        }
    }
    out.push_str("</div></section>");

    let _ = write!(
        out,
        r#"<section class="hl-rail-block"><header><h3>{}</h3>"#,
        page.label("DHCP clients", "DHCP 终端")
    );
    if leases.is_some() {
        let _ = write!(out, r##"<a href="#dhcp-leases">{}</a>"##, page.t("Details"));
    }
    out.push_str("</header>");
    if let Some(leases) = leases.filter(|s| !s.all.is_empty()) {
        out.push_str(r#"<ul class="hl-client-list">"#);
        for item in leases.all.iter().take(5) {
            out.push_str(&rail_client(page, item));
        }
        out.push_str("</ul>");
    } else {
        let message = if leases.is_some() {
            "No active leases found"
        } else {
            "Lease data unavailable"
        };
        let _ = write!(out, r#"<p class="hl-empty">{}</p>"#, page.t(message));
    }
    out.push_str("</section></aside>");
    out
}

fn traffic(page: &Page<'_>, snapshot: &Traffic, bandwidth: bool) -> String {
    let title = page.t("Interface throughput");
    let scope_label = match snapshot.scope {
        Scope::Wan => page.label("WAN interface", "WAN 接口"),
        Scope::Ports => page.label("Physical ports", "物理网口"),
        Scope::None => page.label("No counters", "未上报统计"),
    };
    let counter_word = if snapshot.counters.len() == 1 {
        page.label("counter source", "个计数源")
    } else {
        page.label("counter sources", "个计数源")
    };
    let waiting = page.t("Collecting real-time throughput...");
    let empty = page.t("No interface counters available");
    let upload = page.t("Upload");
    let download = page.t("Download");
    let peak = page.t("Peak");
    let mobile = page.label("Network activity", "网络活动");
    let last = page.label("Now", "现在");
    let inspect = page.label("Inspect traffic samples", "查看流量样本");
    let note = page.label(
        "Rates come from interface counters, not Internet usage totals.",
        "速率来自接口计数，不代表外网流量总量。",
    );
    let mut out = format!(
        r#"<section class="hl-traffic-card" data-traffic data-traffic-scope="{}" data-label-waiting="{}" data-label-empty="{}" data-label-upload="{}" data-label-download="{}">"#,
        scope(snapshot.scope),
        waiting,
        empty,
        upload,
        download
    );
    let _ = write!(
        out,
        r#"<div class="hl-traffic-head"><h3><span>{title}</span><span>{mobile}</span></h3><span class="hl-window"><span data-traffic-span>—</span> · <span data-traffic-count>0</span> {}</span>"#,
        page.label("samples", "点")
    );
    if bandwidth {
        let _ = write!(
            out,
            r#"<a class="hl-traffic-link" href="{}/{}">{}</a>"#,
            crate::cgi::ROOT,
            crate::graph::BANDWIDTH,
            page.label("View all", "查看全部")
        );
    }
    let _ = write!(
        out,
        r#"<div class="hl-traffic-row"><details class="hl-scope"><summary>{scope_label} · {} {counter_word}</summary><div>{note}"#,
        snapshot.counters.len(),
    );
    for counter in &snapshot.counters {
        let _ = write!(
            out,
            r#" <span data-traffic-device="{0}" data-rx="{1}" data-tx="{2}">{0}</span>"#,
            escape(&counter.device),
            counter.rx,
            counter.tx
        );
    }
    let _ = write!(
        out,
        r#"</div></details><div class="hl-traffic-values"><span class="tx" title="{upload}">↑ <strong data-traffic-tx-now>—</strong></span><span class="rx" title="{download}">↓ <strong data-traffic-rx-now>—</strong></span></div></div><span class="hl-peak">{peak} ↑ <span data-traffic-peak-tx>—</span> / ↓ <span data-traffic-peak-rx>—</span></span></div>"#
    );
    let initial = if snapshot.counters.is_empty() {
        &empty
    } else {
        &waiting
    };
    let _ = write!(
        out,
        r#"<figure class="hl-traffic-chart" data-traffic-chart><svg class="hl-traffic-svg" viewBox="0 0 1000 180" preserveAspectRatio="none" role="img" aria-label="{title}" hidden></svg><input type="range" min="0" aria-label="{inspect}" data-traffic-inspect hidden><div class="hl-chart-probe" hidden aria-hidden="true"><span class="tx"></span><span class="rx"></span></div><div class="hl-chart-empty" data-traffic-empty aria-live="polite"><span class="hl-pulse" aria-hidden="true"></span>{initial}</div></figure>"#
    );
    let _ = write!(
        out,
        r#"<div class="hl-time-axis" data-traffic-axis data-now="{last}" hidden></div></section>"#
    );
    out
}

#[test]
fn traffic_does_not_offer_unavailable_bandwidth_or_invent_counters() {
    let lang = crate::i18n::Catalog::read("en".into());
    let page = Page {
        requested_path: "admin/status/overview",
        lang: &lang,
        theme: crate::config::Theme::Auto,
        host: "test",
        recovery: false,
    };
    let snapshot = Traffic {
        scope: Scope::None,
        counters: vec![],
    };
    let restricted = traffic(&page, &snapshot, false);
    assert!(!restricted.contains("href="));
    assert!(!restricted.contains("data-traffic-device"));
    assert!(restricted.contains("No interface counters available"));
    assert!(restricted.contains("data-traffic-inspect hidden"));
    let available = traffic(&page, &snapshot, true);
    assert!(available.contains(r#"href="/cgi-bin/luci/admin/status/realtime/bandwidth""#));
}

fn client_strip(page: &Page<'_>, leases: Option<&Leases>) -> String {
    let title = page.label("DHCP clients", "DHCP 终端");
    let link = if leases.is_some() {
        format!(
            r#"<a class="hl-section-link" href="/cgi-bin/luci/admin/status/overview?view=peers#clients">{}</a>"#,
            page.label("View clients", "查看终端")
        )
    } else {
        String::new()
    };
    let count = if let Some(leases) = leases {
        leases.all.len().to_string()
    } else {
        "—".to_owned()
    };
    let mut out = format!(
        r#"<section class="hl-client-strip" aria-label="{title}"><div class="hl-section-head"><div class="hl-section-title"><h3>{title}</h3><span class="hl-overline">{} · {count}</span></div>{link}</div>"#,
        page.label("Current leases", "当前租约")
    );
    if let Some(leases) = leases.filter(|s| !s.all.is_empty()) {
        out.push_str(r#"<ul class="hl-client-cards">"#);
        for item in leases.all.iter().take(8) {
            out.push_str(&client_card(page, item));
        }
        out.push_str("</ul>");
    } else {
        let message = if leases.is_some() {
            "No active leases found"
        } else {
            "Lease data unavailable"
        };
        let _ = write!(out, r#"<p class="hl-empty-block">{}</p>"#, page.t(message));
    }
    out.push_str("</section>");
    out
}

fn interface_detail(interface: &InterfaceSummary) -> String {
    let device = escape(&interface.device);
    let proto = escape(&interface.proto);
    match (interface.device.as_str(), interface.proto.as_str()) {
        ("", "") => "—".into(),
        ("", _) => proto,
        (_, "") => device,
        _ => format!("{device} · {proto}"),
    }
}

fn insight_panels(
    page: &Page<'_>,
    board: &Json,
    info: &Json,
    interfaces: &[InterfaceSummary],
    ports: &[PortSummary],
    port_section: bool,
) -> String {
    let host = host(board, page);
    let model = model(board);
    let memory = memory_values(info);
    let root = root_values(info);
    let up = ports.iter().filter(|port| port.carrier).count();
    let port_count = if ports.is_empty() {
        "—".to_owned()
    } else {
        format!("{up}/{}", ports.len())
    };
    let mut out = String::from(r#"<div class="hl-insight-grid">"#);

    out.push_str(r#"<section class="hl-panel"><header class="hl-panel-head">"#);
    let _ = write!(
        out,
        r##"<div><p class="hl-overline">{}</p><h3>{}</h3></div><a class="hl-panel-link" href="#system-status">{}</a></header>"##,
        page.label("System", "系统"),
        page.label("Device status", "设备状态"),
        page.t("Details"),
    );
    out.push_str(r#"<dl class="hl-panel-facts">"#);
    let facts = [
        (page.t("Hostname"), escape(&host)),
        (page.t("Model"), escape(&model)),
        (
            page.label("Uptime", "运行时间").to_owned(),
            escape(&uptime_text(info)),
        ),
        (
            page.label("Load Average", "平均负载").to_owned(),
            escape(&load_text(info)),
        ),
    ];
    for (label, value) in facts {
        let _ = write!(out, r#"<div><dt>{}</dt><dd>{}</dd></div>"#, label, value);
    }
    out.push_str("</dl>");
    if let Some((used, total)) = memory {
        out.push_str(&meter(page.label("Memory", "内存"), used, total));
    }
    if let Some((used, total)) = root {
        out.push_str(&meter(page.label("Storage", "存储"), used, total));
    }
    out.push_str("</section>");

    let _ = write!(
        out,
        r#"<section class="hl-panel"><header class="hl-panel-head"><div><p class="hl-overline">{} · {port_count}</p><h3>{}</h3></div><a class="hl-panel-link" href="/cgi-bin/luci/admin/status/overview?view=peers#topology">{}</a></header>"#,
        page.label("Ports", "端口"),
        page.label("Network interfaces", "网络接口"),
        page.label("Topology", "拓扑图"),
    );
    if interfaces.is_empty() {
        let _ = write!(
            out,
            r#"<p class="hl-empty-block">{}</p>"#,
            page.label("No interfaces reported", "未上报接口")
        );
    } else {
        out.push_str(r#"<div class="hl-interface-list">"#);
        for interface in interfaces.iter().take(6) {
            let (state_label, state_class) = interface_state(page, interface.up);
            let detail = interface_detail(interface);
            let name = escape(&interface.name);
            let address = escape(&interface.address);
            let _ = write!(
                out,
                r#"<div class="hl-interface-row" data-state="{state_class}"><span class="hl-interface-mark" aria-hidden="true"></span><span class="hl-interface-copy"><strong title="{name}">{name}</strong><small title="{detail}">{detail}</small></span><span class="hl-interface-address" title="{address}">{address}</span><span class="hl-interface-state">{state_label}</span></div>"#
            );
        }
        out.push_str("</div>");
    }
    let extra = interfaces.len().saturating_sub(6);
    if extra > 0 {
        let more = format!(
            "{extra} {}",
            page.label("more reported interfaces", "个接口未展开")
        );
        let _ = write!(out, r#"<p class="hl-panel-note">{}</p>"#, escape(&more));
    }
    if port_section {
        let _ = write!(
            out,
            r##"<p class="hl-panel-note"><a href="#port-status">{}</a></p>"##,
            page.label("View port status", "查看端口状态")
        );
    }
    out.push_str("</section></div>");
    out
}

fn mobile_status(page: &Page<'_>, interfaces: &[InterfaceSummary], counts: &Counts) -> String {
    let address = interfaces
        .iter()
        .find(|interface| interface.name == "lan" && interface.address != "—")
        .or_else(|| interfaces.iter().find(|interface| interface.address != "—"))
        .map_or_else(
            || "—".to_owned(),
            |interface| escape(address_host(&interface.address)),
        );
    let state = network_state(interfaces);
    let state_label = network_state_label(page, state);
    let label = page.label("Status overview", "状态概览");
    let local_label = page.label("Local address", "本地地址");
    let mut out = format!(
        r#"<section class="hl-mobile-status" aria-label="{label}"><div class="hl-mobile-address" aria-label="{local_label}"><strong title="{address}">{address}</strong><span class="hl-mobile-state"><span class="hl-status-dot" data-state="{state}" aria-hidden="true"></span>{state_label}</span></div><div class="hl-mobile-kpis">"#
    );
    for (kind, value, caption) in counts {
        let _ = write!(
            out,
            r#"<div class="hl-mobile-kpi">{}<span>{}</span><strong>{}</strong></div>"#,
            glyph(kind),
            caption,
            escape(value),
        );
    }
    out.push_str("</div></section>");
    out
}

pub(super) fn start(
    page: &Page<'_>,
    board: &Json,
    info: &Json,
    net: &Network,
    ports: Option<&[PortSummary]>,
    leases: Option<&Leases>,
    bandwidth: bool,
) -> String {
    let snapshot = super::traffic::collect(net);
    let interfaces = interface_summaries(net);
    let counts = counts(page, ports.unwrap_or_default(), &interfaces, leases);
    let mut out = String::from(r#"<div class="hl-dashboard">"#);
    out.push_str(&rail(page, board, info, ports, leases, &counts));
    out.push_str(r#"<div class="hl-dashboard-main"><div class="hl-dashboard-top">"#);
    out.push_str(&mobile_status(page, &interfaces, &counts));
    out.push_str(&traffic(page, &snapshot, bandwidth));
    out.push_str(&client_strip(page, leases));
    out.push_str(&insight_panels(
        page,
        board,
        info,
        &interfaces,
        ports.unwrap_or_default(),
        ports.is_some(),
    ));
    out.push_str("</div>");
    out
}

#[test]
fn no_lease_service_is_distinct_from_a_reported_empty_list() {
    use crate::{config::Theme, i18n::Catalog};
    let page = Page {
        requested_path: "admin/status/overview",
        lang: &Catalog::read("en".into()),
        theme: Theme::Auto,
        host: "Atlas",
        recovery: false,
    };
    let empty = Leases::default();
    for (leases, expected, notice) in [
        (None, "—", "Lease data unavailable"),
        (Some(&empty), "0", "No active leases found"),
    ] {
        let values = counts(&page, &[], &[], leases);
        let rail = rail(&page, &Json::Null, &Json::Null, None, leases, &values);
        let mobile = mobile_status(&page, &[], &values);
        let strip = client_strip(&page, leases);
        assert!(rail.contains(notice) && strip.contains(notice));
        assert!(!rail.contains("href=\"#port-status\""));
        assert_eq!(rail.contains("href=\"#dhcp-leases\""), leases.is_some());
        assert_eq!(strip.contains("view=peers#clients"), leases.is_some());
        for label in ["Clients", "Leases"] {
            assert!(rail.contains(&format!("<strong>{expected}</strong><span>{label}</span>")));
            assert!(mobile.contains(&format!("<span>{label}</span><strong>{expected}</strong>")));
        }
    }
}
