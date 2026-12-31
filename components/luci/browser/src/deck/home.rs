//! The overview. All numbers refer to the same router snapshot as the port,
//! radio and client inspectors.

use super::draw::{self, Quality};
use super::hardware::sensor;
use super::state::{Band, Client, Point, list, num, physical_device, strings, text};
use super::view::{NONE, Scene, address, empty, or_none, speed, strings_of};
use super::wan;
use crate::html::escape;
use crate::json::Json;
use std::fmt::Write as _;

pub const BANDWIDTH: &str = "/cgi-bin/luci/admin/status/realtime/bandwidth";

const PROBES: [(&str, &str); 7] = [
    ("gateway", "网关"),
    ("baidu", "百度"),
    ("bilibili", "哔哩哔哩"),
    ("wechat", "微信"),
    ("cloudflare", "Cloudflare"),
    ("google", "Google"),
    ("github", "GitHub"),
];

/// Small local marks. No third-party image requests from the console.
fn mark(id: &str) -> &'static str {
    match id {
        "baidu" => {
            r##"<g fill="#3159df"><ellipse cx="3" cy="9" rx="2" ry="3"/><ellipse cx="8" cy="5" rx="2.3" ry="3.4"/><ellipse cx="14.3" cy="5" rx="2.2" ry="3.4"/><ellipse cx="19" cy="9" rx="2" ry="3"/><path d="M3 17Q11 3 19 17Q20 22 11 20Q2 22 3 17Z"/></g>"##
        }
        "bilibili" => {
            r##"<g stroke="#ef709d" stroke-width="2.4" fill="none" stroke-linecap="round"><rect x="2" y="6" height="13" width="18" rx="3.2"/><path d="m6 2 4 4m6-4-4 4M7 11v3m8-3v3"/></g>"##
        }
        "wechat" => {
            r##"<g fill="#28b560"><path d="M4 14Q-1 11 2 6Q7 0 14 5Q18 9 14 13Q11 17 6 15L3 17Z"/><path stroke="var(--canvas)" stroke-width="1.5" d="M19 18Q25 12 18 9Q11 6 8 12Q6 20 16 19L20 21Z"/></g><g fill="#fff"><circle cx="6" cy="8" r="1"/><circle cx="11" cy="8" r="1"/><circle cx="12" cy="13" r=".9"/><circle cx="17" cy="13" r=".9"/></g>"##
        }
        "github" => {
            r#"<path fill="currentColor" d="M11 1 A10 10 0 0 0 8 20.5 V18 Q5 19 4 16 L3 15 Q4 14.5 5.5 16 Q6.5 17 8 16.5 L8.5 15.4 C4 14.5 3.5 10 5.6 7.8 L5.5 4.8 Q7 4.8 8.7 5.9 Q11 5.2 13.5 5.9 Q15 4.8 16.6 4.8 L16.4 7.8 C18.4 10.4 18 14.6 13.5 15.3 Q14.5 16.4 14.3 20.5 A10 10 0 0 0 11 1Z"/>"#
        }
        "cloudflare" => {
            r##"<path fill="#ed851d" d="M1 16q0-4 4-4-1-4 3-4 4-8 10 .6L15 15H1Z"/><path fill="#ffac48" d="m15.5 16 2-5c3-1 5 1 5 5Z"/>"##
        }
        "google" => {
            r##"<g fill="none" stroke-width="4"><path stroke="#4385ef" d="M10 11h9q0 5-3 6.5"/><path stroke="#3ba657" d="M17 17A8 8 0 0 1 4 15"/><path stroke="#f9bc07" d="M4 15a8 8 0 0 1 0-8"/><path stroke="#df4737" d="M4 7a8 8 0 0 1 13-2"/></g>"##
        }
        _ => {
            r#"<g stroke="currentColor" stroke-width="1.5" fill="none"><circle cx="11" cy="11" r="8.4"/><ellipse cx="11" cy="11" rx="3.8" ry="8.4"/><path d="M3 9h16M3 13h16"/></g>"#
        }
    }
}

fn latency(scene: &Scene<'_>) -> String {
    if !scene.probes {
        return String::new();
    }
    let mut out = format!(
        r#"<div class="dk-probes" role="group" aria-label="{}">"#,
        scene.t("Link latency", "线路延迟探针")
    );
    for (id, zh) in PROBES {
        let name = if scene.zh || id != "gateway" {
            zh
        } else {
            "Gateway"
        };
        let result = scene.board.latency.iter().find(|(key, _)| key == id);
        let (class, value) = match result {
            None if scene.board.latency.is_empty() => ("wait", NONE.to_owned()),
            None => continue,
            Some((_, None)) => ("weak", scene.t("Timeout", "超时").to_owned()),
            Some((_, Some(ms))) => (
                match ms {
                    ..250. => "good",
                    250.0..400. => "fair",
                    _ => "weak",
                },
                if *ms < 10. {
                    format!("{ms:.1}ms")
                } else {
                    format!("{ms:.0}ms")
                },
            ),
        };
        let _ = write!(
            out,
            r#"<span class="dk-probe-tile" title="{name} · {value}"><svg viewBox="0 0 22 22" role="img" aria-label="{name}">{}</svg><span class="dk-q {class}">{value}</span></span>"#,
            mark(id)
        );
    }
    out.push_str("</div>");
    out
}

fn health(scene: &Scene<'_>, interface: &Json) -> String {
    let history = wan::health(scene.board, interface);
    let (up, down) = history.coverage();
    let coverage = up + down;
    let summary = match coverage {
        86400 => format!("{:.2}%", up as f64 / 864.),
        0 => scene.t("No history", "暂无记录").into(),
        _ => format!(
            "{} {}",
            scene.t("Observed", "已记录"),
            scene.duration(coverage as f64)
        ),
    };
    let reconnects = if history.reconnects > 0 || coverage == 86400 {
        if scene.zh {
            format!("重连 {} 次", history.reconnects)
        } else {
            format!("Reconnects {}", history.reconnects)
        }
    } else {
        String::new()
    };
    let class = match (down, coverage) {
        (0, 86400) => "good",
        (0, _) => "",
        _ => "fair",
    };
    let mut out = format!(
        r#"<div class="dk-health"><div>{} <b class="dk-q {class}">{summary}</b><span>{reconnects}</span></div><div class="dk-hours-link">"#,
        scene.t("24h link health", "24h 线路健康")
    );
    for (i, h) in history.hours.iter().enumerate() {
        let state = if h.up + h.down == 0 {
            scene.t("No data", "无记录").to_owned()
        } else {
            format!(
                "{} {} · {} {}",
                scene.t("Up", "在线"),
                scene.duration(h.up as f64),
                scene.t("Down", "离线"),
                scene.duration(h.down as f64)
            )
        };
        let _ = write!(
            out,
            r#"<i class="{}" title="−{}h ~ −{}h · {state}"></i>"#,
            h.class(),
            24 - i,
            23 - i
        );
    }
    out.push_str("</div></div>");
    out
}

fn summary(scene: &Scene<'_>, facts: &str) -> String {
    let board = scene.board;
    let ports = board.ports();
    let up = ports.iter().filter(|p| p.up()).count();
    let mut stats = String::from(r#"<div class="dk-kpis">"#);
    if scene.ui.narrow {
        let gateway = list(board.base(), "interfaces")
            .iter()
            .find(|row| text(row, "name") == "lan" && row.get("up") == Some(&Json::Bool(true)))
            .and_then(|lan| strings_of(lan, "ip4"))
            .map(|ip| escape(address(ip)))
            .unwrap_or_else(|| escape(text(board.base(), "host")));
        let _ = write!(
            stats,
            r#"<a href="?view=hardware" data-act="view:hardware">{gateway}</a>"#
        );
    }
    let mut item = |target: &str, value: String, label: &str, path: &str| {
        let _ = write!(
            stats,
            r#"<button type="button" data-act="view:{target}" aria-label="{label} {value}"><svg class="dk-mark" viewBox="0 0 16 16" aria-hidden="true"><path d="{path}"/></svg><b>{value}</b> <span>{label}</span></button>"#
        );
    };
    item(
        "hardware",
        format!("{up}/{}", ports.len()),
        scene.t("ports", "口"),
        "M2 3h12v9h-4v2H6v-2H2ZM5 3v3m3-3v3m3-3v3",
    );
    item(
        "radio",
        board.radios().iter().filter(|r| r.up).count().to_string(),
        scene.t("radios", "射频"),
        "M1 6q7-7 14 0M3.5 8.5q4.5-4.5 9 0M6 11q2-2 4 0M8 13.5h.1",
    );
    item(
        "clients",
        scene.online().count().to_string(),
        scene.t("clients", "终端"),
        "M2 3h12v8H2ZM1 13.5h14",
    );
    stats.push_str("</div>");
    let header = format!(
        r#"<div class="dk-model" data-model data-keep></div><button type="button" class="dk-uptime" data-act="view:hardware" title="{}">{} · {} {}</button>"#,
        escape(text(board.base(), "model")),
        escape(text(board.base(), "host")),
        scene.t("Up", "运行"),
        or_none(num(board.live(), "uptime").map(|n| scene.duration(n))),
    );
    if scene.ui.narrow {
        format!(r#"{stats}<section class="dk-router">{header}{facts}</section>"#)
    } else {
        format!(r#"<section class="dk-router">{header}{stats}{facts}</section>"#)
    }
}

fn system(scene: &Scene<'_>) -> String {
    let b = scene.board;
    let cpu = or_none(b.processor().map(|n| format!("{n:.1}%")));
    let ram = or_none(
        b.memory()
            .map(|(u, t)| format!("{} / {}", draw::bytes(u), draw::bytes(t))),
    );
    let mut out = scene.row(
        scene.t("CPU / Memory", "CPU / 内存"),
        &format!("{cpu} &nbsp; {ram}"),
    );
    if b.temperature("cpu_thermal").is_some() {
        let temp = sensor(scene, "cpu_thermal");
        if let Some(watts) = b.watts() {
            out.push_str(&scene.row(
                scene.t("Temp. / Power", "温度 / 功耗"),
                &format!("{temp} &nbsp; {watts:.1} W"),
            ));
        } else {
            out.push_str(&scene.row(scene.t("Temperature", "温度"), &temp));
        }
    } else if let Some(watts) = b.watts() {
        out.push_str(&scene.row(scene.t("Power", "功耗"), &format!("{watts:.1} W")));
    }
    out
}

fn rates(point: Option<Point>) -> String {
    let up = or_none(point.map(|p| draw::bitrate(p.up)));
    let down = or_none(point.map(|p| draw::bitrate(p.down)));
    format!(
        r#"<span class="dk-flow"><span class="dk-up">↑ {up}</span><span class="dk-down">↓ {down}</span></span>"#
    )
}

fn usage(scene: &Scene<'_>) -> (&'static str, String) {
    let Some((bytes, complete)) = scene.board.traffic_total() else {
        return (scene.t("Sampled traffic", "采样流量"), NONE.to_owned());
    };
    let title = if complete {
        scene.t("24h total", "24 小时总计")
    } else {
        scene.t("Sampled traffic", "采样流量")
    };
    (title, draw::bytes(bytes))
}

fn rail(scene: &Scene<'_>) -> String {
    let board = scene.board;
    let Some(wan) = board.uplink() else {
        let facts = format!(r#"<dl class="dk-facts">{}</dl>"#, system(scene));
        return summary(scene, &facts) + &latency(scene);
    };
    let ports = board.ports();
    let port = ports.iter().find(|p| p.name == physical_device(wan));
    let online =
        wan.get("up") == Some(&Json::Bool(true)) && port.is_none_or(|p| p.carrier != Some(false));
    let (label, total) = usage(scene);
    let ip = or_none(strings_of(wan, "ip4").map(|a| escape(address(a))));
    let mut facts = scene.row("WAN IPv4", &ip);
    facts.push_str(&scene.row(
        scene.t("IPv6 prefix", "IPv6 前缀"),
        &or_none(board.prefix(wan).map(escape)),
    ));
    facts.push_str(&system(scene));
    let mut values = String::new();
    if text(board.base(), "scope") == "wan" {
        let _ = write!(
            values,
            r#"<dl class="dk-facts dk-uplink-rates">{}{}</dl>"#,
            scene.row(label, &total),
            scene.row(
                scene.t("Live rate", "实时速率"),
                &rates(board.internet_rate())
            )
        );
    }
    let mut physical = String::new();
    if let Some(mbps) = port.and_then(|p| p.speed) {
        physical.push_str(&scene.row(scene.t("Negotiated speed", "协商速率"), &speed(mbps as f64)));
    }
    let gateway = match text(wan, "gw4") {
        "" => text(wan, "gw6"),
        v => v,
    };
    if !gateway.is_empty() {
        physical.push_str(&scene.row(scene.t("Gateway", "网关"), &escape(gateway)));
    }
    if !physical.is_empty() {
        let _ = write!(values, r#"<dl class="dk-facts">{physical}</dl>"#);
    }
    let facts = format!(
        r#"<h3 class="dk-wan"><span class="dk-dot {}"></span>{} <small>{}</small></h3><dl class="dk-facts">{facts}</dl>"#,
        if online { "good" } else { "weak" },
        escape(&text(wan, "name").to_uppercase()),
        escape(&text(wan, "proto").to_uppercase()),
    );
    let router = summary(scene, &facts);
    format!(
        r#"{router}<section class="dk-block"><h3><svg viewBox="0 0 22 22" aria-hidden="true">{}</svg>{}<small class="dk-wan-ip">{ip}</small><small>{}</small></h3>{values}{}{}</section>"#,
        mark("gateway"),
        if scene.ui.narrow {
            scene.t("ISP health", "ISP 健康")
        } else {
            scene.t("Internet access", "宽带接入")
        },
        if online {
            or_none(
                num(wan, "uptime")
                    .map(|v| format!("{} {}", scene.t("Connected", "已连接"), scene.duration(v))),
            )
        } else {
            scene.t("Offline", "未连接").to_owned()
        },
        health(scene, wan),
        latency(scene)
    )
}

fn traffic(scene: &Scene<'_>) -> String {
    let board = scene.board;
    let scope = text(board.base(), "scope");
    let title = if scope == "ports" {
        scene.t("Live port traffic", "网口实时吞吐")
    } else if scene.ui.narrow {
        scene.t("Network activity", "网络活动")
    } else {
        scene.t("Live internet throughput", "互联网实时吞吐")
    };
    let mut all = String::new();
    if scene.ui.narrow && scene.ui.bandwidth {
        let _ = write!(
            all,
            r#"<a href="{BANDWIDTH}">{}</a>"#,
            scene.t("View all", "查看全部")
        );
    }
    let now = board.rate("wan");
    let series = board.series("wan");
    let span = series
        .and_then(|s| {
            Some((s.last().at - s.points().next()?.at).clamp(2., super::state::WAN_WINDOW))
        })
        .unwrap_or(2.);
    let points = series.map(|s| draw::window(s, span)).unwrap_or_default();
    let (label, total) = usage(scene);
    let mut out = format!(
        r#"<section class="dk-traffic"><div class="dk-traffic-head"><h3>{title}</h3>{all}<span>{label} <b>{total}</b></span>{}"#,
        rates(now)
    );
    if let (Some(last), Some(first)) = (now, points.first()) {
        let peak = draw::peak(&points);
        let age = (last.at - first.at).max(2.);
        let duration = if scene.zh && age >= 60. {
            format!("{:.0} 分钟", age / 60.)
        } else {
            scene.duration(age)
        };
        let _ = write!(
            out,
            r#"<small><span>{} ↑ {} / ↓ {} &nbsp; </span>{} {}</small></div>"#,
            scene.t("Peak", "峰值"),
            draw::bitrate(peak.up),
            draw::bitrate(peak.down),
            scene.t("Last", "近"),
            duration
        );
        out.push_str(&draw::throughput(
            span,
            "wan",
            scene.t("Upload above, download below", "上方上传，下方下载"),
            false,
        ));
        out.push_str(&draw::time_axis(
            num(board.live(), "time"),
            span,
            4,
            scene.t("Now", "现在"),
        ));
    } else {
        let message = if strings(board.base(), "uplink").is_empty() {
            scene.t("No readable uplink counters", "暂无可读取的上行计数")
        } else {
            scene.t("Waiting for the next sample…", "等待下一次采样…")
        };
        let _ = write!(
            out,
            r#"</div><div class="dk-chart dk-wait"><span>{message}</span></div>"#
        );
    }
    out.push_str("</section>");
    out
}

fn volume(client: &Client) -> Option<f64> {
    client.total.map(|(down, up)| down + up)
}
fn activity(client: &Client) -> f64 {
    client.rate.map_or(0., |r| r.down + r.up)
}

fn tiles(scene: &Scene<'_>, active: &[&Client]) -> String {
    if active.is_empty() {
        return String::new();
    }
    let mut ranked = active.to_vec();
    ranked.sort_by(|a, b| {
        volume(b)
            .unwrap_or_default()
            .total_cmp(&volume(a).unwrap_or_default())
            .then_with(|| activity(b).total_cmp(&activity(a)))
    });
    ranked.truncate(if scene.ui.narrow { 5 } else { 10 });
    let all = if scene.ui.narrow {
        format!(
            r#"<a href="?view=clients" data-act="view:clients">{} {} ›</a>"#,
            scene.t("All", "全部"),
            scene.online().count()
        )
    } else {
        String::new()
    };
    let mut out = format!(
        r#"<section class="dk-active"><h3>{}{all}</h3><div class="dk-tiles">"#,
        scene.t("Active clients", "活跃终端")
    );
    for &client in &ranked {
        let value = volume(client)
            .filter(|bytes| *bytes > 0.)
            .map_or_else(|| draw::bitrate(activity(client)), draw::bytes);
        let name = scene.name(client);
        let ip = escape(client_address(client));
        let hint = if ranked
            .iter()
            .any(|c| c.name == client.name && c.mac != client.mac)
        {
            let access = if client.wireless() {
                client.band.name().to_owned()
            } else {
                escape(&client.via.to_uppercase())
            };
            format!("{access} · ")
        } else {
            String::new()
        };
        let _ = write!(
            out,
            r#"<button type="button" class="dk-tile" data-key="{mac}" data-act="client:{mac}" title="{name} {ip}"><span>{}</span><strong>{name}</strong><em class="dk-tile-ip">{ip}</em><small>{hint}{value}</small></button>"#,
            client.kind.art(),
            mac = escape(&client.mac)
        );
    }
    out.push_str("</div></section>");
    out
}

fn bands(scene: &Scene<'_>) -> (Band, Vec<(&'static str, String)>) {
    let mut bands: Vec<_> = scene
        .board
        .radios()
        .into_iter()
        .map(|r| r.band)
        .filter(|b| *b != Band::Unknown)
        .collect();
    bands.dedup();
    let band = if bands.contains(&scene.ui.band) {
        scene.ui.band
    } else {
        bands.first().copied().unwrap_or(Band::Unknown)
    };
    (
        band,
        bands
            .iter()
            .map(|b| (b.name(), b.name().to_owned()))
            .collect(),
    )
}

fn stations<'a>(scene: &'a Scene<'_>, band: Band) -> Vec<(&'a Client, i64)> {
    scene
        .online()
        .filter(|c| c.band == band)
        .filter_map(|c| Some((c, c.signal?)))
        .collect()
}

fn air(scene: &Scene<'_>, band: Band, choices: &[(&str, String)]) -> String {
    let stations = stations(scene, band);
    let count = |q| {
        stations
            .iter()
            .filter(|(_, signal)| Quality::of(*signal) == q)
            .count()
    };
    let mut labels = String::new();
    let mut bar = String::new();
    for q in [Quality::Good, Quality::Fair, Quality::Weak] {
        let n = count(q);
        let _ = write!(
            labels,
            r#"<span>{} <b class="dk-q {}">{n}</b></span>"#,
            scene.grade(q),
            q.class()
        );
        if n > 0 {
            let _ = write!(bar, r#"<i class="{}" style="flex:{n}"></i>"#, q.class());
        }
    }
    let wifi = scene.online().filter(|c| c.wireless()).count();
    let sampled = stations.len();
    let weak = sampled - count(Quality::Good);
    let note = if sampled == 0 {
        scene.t("No samples", "暂无信号样本").to_owned()
    } else if weak == 0 {
        scene.t("Good coverage", "本频段覆盖良好").to_owned()
    } else {
        format!(
            "{weak} {}",
            scene.t("weak (<−65 dBm)", "台弱信号 (<−65 dBm)")
        )
    };
    format!(
        r#"<div class="dk-air"><div class="dk-section-head"><h3>{}</h3>{}<a href="?view=radio" data-act="view:radio">{}</a></div><div class="dk-grades">{labels}</div><div class="dk-stack">{bar}</div><div class="dk-coverage"><span>{} {} {sampled} / {wifi} {}</span><span class="dk-q {}">{note}</span></div></div>"#,
        scene.t("Wi-Fi experience", "无线体验"),
        scene.choice("band", band.name(), choices),
        scene.t("View radios", "查看射频"),
        band.name(),
        scene.t("sampled", "已采样"),
        scene.t("wireless", "台无线终端"),
        if weak > 0 {
            "fair"
        } else if sampled > 0 {
            "good"
        } else {
            ""
        }
    )
}

fn network(scene: &Scene<'_>) -> String {
    let dns = scene
        .board
        .uplink()
        .map(|iface| strings(iface, "dns"))
        .unwrap_or_default();
    let mut items = String::new();
    let mut item = |name: &str, val: String| {
        let _ = write!(items, "<div><dt>{name}</dt><dd>{val}</dd></div>");
    };
    let interfaces = list(scene.board.base(), "interfaces");
    let zone = |name: &str| {
        interfaces
            .iter()
            .find(|row| text(row, "name") == name)
            .map(|row| text(row, "zone"))
    };
    let hosts = list(scene.board.base(), "hosts");
    for (id, label) in [
        ("lan", scene.t("LAN clients", "内部域")),
        ("iot", scene.t("IoT clients", "IoT 域")),
    ] {
        if interfaces.iter().any(|row| text(row, "zone") == id) {
            let count = scene
                .online()
                .filter(|c| {
                    hosts
                        .iter()
                        .any(|h| text(h, "mac") == c.mac && zone(text(h, "if")) == Some(id))
                })
                .count();
            item(label, format!("{count} {}", scene.t("devices", "台")));
        }
    }
    if let Some((n, _)) = scene.board.connections() {
        item(scene.t("Conntrack", "连接追踪"), draw::count(n));
    }
    if !dns.is_empty() {
        item("DNS", dns.len().to_string());
    }
    if items.is_empty() {
        return String::new();
    }
    format!(
        r#"<div class="dk-zone"><div class="dk-section-head"><h3>{}</h3><a href="?view=topology" data-act="view:topology">{}</a></div><dl>{items}</dl><span>{}</span></div>"#,
        scene.t("Network zones and DNS", "网络域与 DNS"),
        scene.t("View topology", "查看拓扑"),
        escape(&dns.join(" · "))
    )
}

/// One point per sampled station on the selected band. Offset collisions
/// vertically so clients at the same strength remain selectable.
pub fn density(scene: &Scene<'_>) -> String {
    let (band, choices) = bands(scene);
    let compact = scene.ui.narrow && scene.ui.view == "home";
    let samples = stations(scene, band);
    let weak = samples.iter().filter(|(_, dbm)| *dbm < -65).count();
    let quality = samples
        .iter()
        .map(|(_, dbm)| *dbm)
        .min()
        .map_or("", |dbm| Quality::of(dbm).class());
    let status = if samples.is_empty() {
        scene.t("No samples", "暂无采样").to_owned()
    } else if weak == 0 {
        scene.t("Good", "良好").to_owned()
    } else {
        format!("{weak} {}", scene.t("weak clients", "台弱信号"))
    };
    let heading = if compact {
        format!(
            r#"<div class="dk-section-head"><h3>{} <small class="dk-q {quality}">{status}</small></h3>{}</div>"#,
            scene.t("Wi-Fi coverage", "无线覆盖"),
            scene.choice("band", band.name(), &choices),
        )
    } else {
        format!(
            r#"<h3>{} <small class="dk-q {quality}">{} {status}</small></h3>"#,
            scene.t("Signal distribution", "无线信号覆盖密度"),
            band.name()
        )
    };
    let mut out = format!(r#"<section class="dk-density">{heading}<div class="dk-scale">"#);
    let mut positions = [0usize; 61];
    for (client, signal) in &samples {
        let position = (*signal).clamp(-90, -30);
        let bucket = (position + 90) as usize;
        let neighbors = positions[bucket.saturating_sub(1)..=(bucket + 1).min(60)]
            .iter()
            .sum::<usize>();
        positions[bucket] += 1;
        let offset = [0, -6, 6, -11, 11][neighbors % 5];
        let percent = (position + 90) as f64 / 60. * 100.;
        let _ = write!(
            out,
            r#"<button type="button" class="dk-blip {}" data-key="{mac}" data-act="client:{mac}" style="left:{percent:.2}%;margin-top:{offset}px" title="{name} · {signal} dBm" aria-label="{name} · {signal} dBm"></button>"#,
            Quality::of(*signal).class(),
            name = scene.name(client),
            mac = escape(&client.mac)
        );
    }
    out.push_str(r#"</div><div class="dk-marks">"#);
    for dbm in (-90..=-30).step_by(5) {
        let _ = write!(out, "<span>{dbm}</span>");
    }
    out.push_str("</div></section>");
    out
}

fn wireless(scene: &Scene<'_>) -> String {
    let (band, choices) = bands(scene);
    let network = network(scene);
    if choices.is_empty() {
        return network;
    }
    let mut radios = String::new();
    for radio in scene.board.radios() {
        let count = scene.online().filter(|c| c.via == radio.dev).count();
        let _ = write!(
            radios,
            r#"<button type="button" data-act="band:{}"><span class="dk-radio-mark">{}</span><span><b>{}</b><small>CH {} / {} MHz</small></span><span class="dk-radio-state"><span class="dk-q {}">{}</span><small>{count} {}</small></span></button>"#,
            radio.band.name(),
            radio.band.name(),
            escape(&radio.ssid),
            or_none(radio.channel.map(|n| n.to_string())),
            radio.width,
            if radio.up { "good" } else { "" },
            if radio.up {
                scene.t("Online", "在线")
            } else {
                scene.t("Offline", "离线")
            },
            scene.t("clients", "台")
        );
    }
    if scene.ui.narrow {
        return format!(
            r#"{}<section class="dk-networks">{network}<div class="dk-section-head"><h3>{}</h3><a href="?view=radio" data-act="view:radio">{}</a></div><div class="dk-air-links">{radios}</div></section>"#,
            density(scene),
            scene.t("Wi-Fi", "无线网络"),
            scene.t("View radios", "查看射频"),
        );
    }
    format!(
        r#"<section class="dk-wireless"><div class="dk-air-row">{}{network}</div><div class="dk-air-links">{radios}</div>{}</section>"#,
        air(scene, band, &choices),
        density(scene)
    )
}

fn client_address(client: &Client) -> &str {
    if client.ip.is_empty() {
        client.ip6.first().map_or(NONE, String::as_str)
    } else {
        &client.ip
    }
}

fn table(scene: &Scene<'_>, mut ranked: Vec<&Client>) -> String {
    let mut out = format!(
        r#"<section class="dk-heavy"><div class="dk-section-head"><h3>{}</h3><a href="?view=clients" data-act="view:clients">{} {} {} ›</a></div><div class="dk-table dk-top"><div class="dk-head"><span>{}</span><span>{}</span><span>{}</span><span>{}</span><span>{}</span></div>"#,
        scene.t("Top clients by live traffic", "实时高流量终端"),
        scene.t("All", "全部"),
        scene.online().count(),
        scene.t("clients", "台终端"),
        scene.t("Device", "设备"),
        scene.t("Access / IP", "接入与 IP"),
        scene.t("Band / signal", "频段 / 信号"),
        scene.t("Live rate", "实时速率"),
        scene.t("Since joining", "本次连接流量")
    );
    ranked.sort_by(|a, b| {
        activity(b)
            .total_cmp(&activity(a))
            .then_with(|| a.mac.cmp(&b.mac))
    });
    if ranked.is_empty() {
        out.push_str(&empty(scene.t("No active clients", "暂无活跃终端")));
    }
    for client in ranked.into_iter().take(4) {
        let ip = client_address(client);
        let band = if client.wireless() {
            let frequency = match client.band {
                Band::Two => "2.4 GHz",
                Band::Five => "5 GHz",
                Band::Six => "6 GHz",
                _ => "Wi-Fi",
            };
            let signal = client
                .signal
                .map(|dbm| {
                    format!(
                        r#" <span class="dk-q {}">{dbm} dBm</span>"#,
                        Quality::of(dbm).class()
                    )
                })
                .unwrap_or_default();
            format!("{frequency}{signal}")
        } else if client.via.is_empty() {
            scene.t("Unknown link", "未知接入").to_owned()
        } else {
            format!(
                "{} {}",
                scene.t("Wired", "有线直连"),
                escape(&client.via.to_uppercase())
            )
        };
        let _ = write!(
            out,
            r#"<button type="button" class="dk-row" data-key="{mac}" data-act="client:{mac}"><span class="dk-who">{}<b>{}</b></span><span>{}</span><span>{band}</span><span class="dk-live">{}</span><span class="dk-sum">{}</span></button>"#,
            client.kind.art(),
            scene.name(client),
            escape(ip),
            scene.flow(client.rate.map(|p| p.up), client.rate.map(|p| p.down)),
            or_none(volume(client).map(draw::bytes)),
            mac = escape(&client.mac)
        );
    }
    out.push_str("</div></section>");
    out
}

pub fn render(scene: &Scene<'_>) -> String {
    let active: Vec<_> = scene
        .online()
        .filter(|c| activity(c) > 0. || volume(c).is_some_and(|bytes| bytes > 0.))
        .collect();
    let mut shortcuts = String::new();
    if scene.ui.narrow {
        shortcuts.push_str(r#"<nav class="dk-shortcuts">"#);
        for (view, label, path) in [
            (
                "topology",
                scene.t("Topology", "拓扑"),
                "M6 1.5h4V5H6zM1 11h5v3H1zm9 0h5v3h-5zM8 5v3M3.5 11V8h9v3",
            ),
            (
                "hardware",
                scene.t("Hardware", "硬件"),
                "M3.5 3.5h9v9h-9zM6 1v2.5M10 1v2.5M6 12.5V15M10 12.5V15M1 6h2.5M1 10h2.5M12.5 6H15M12.5 10H15M6 6h4v4H6z",
            ),
            (
                "details",
                scene.t("Details", "状态详情"),
                "M2 13.5h12M3 10V7m5 3V2m5 8V5",
            ),
        ] {
            let action = if view == "details" {
                String::new()
            } else {
                format!(r#" data-act="view:{view}""#)
            };
            let _ = write!(
                shortcuts,
                r#"<a href="?view={view}"{action}><svg class="dk-mark" viewBox="0 0 16 16" aria-hidden="true"><path d="{path}"/></svg>{label}</a>"#
            );
        }
        shortcuts.push_str("</nav>");
    }
    format!(
        r#"<div class="dk dk-home"><aside class="dk-side">{}</aside><div class="dk-main">{}{}{}{shortcuts}{}</div></div>"#,
        rail(scene),
        traffic(scene),
        tiles(scene, &active),
        wireless(scene),
        table(scene, active)
    )
}

#[cfg(test)]
mod tests {
    use super::super::{
        state::{
            Board,
            tests::{FULL, board},
        },
        view::Ui,
    };
    use super::*;
    use crate::json::parse;

    fn page(board: &Board, band: Band) -> String {
        render(&Scene {
            board,
            ui: &Ui {
                band,
                ..Ui::default()
            },
            clients: &board.clients(),
            zh: true,
            events: false,
            probes: false,
        })
    }

    #[test]
    fn first_load_waits_then_shows_measured_rates_and_only_available_sensors() {
        let mut initial = Board::default();
        initial.ingest(parse(FULL).unwrap());
        assert!(page(&initial, Band::Five).contains("等待下一次采样"));
        let html = page(&board(), Band::Five);
        assert!(html.contains("↑ 500 Kbps") && html.contains("↓ 1.00 Mbps"));
        assert!(html.contains("198.51.100.2") && html.contains("24h 线路健康"));
        assert!(!html.contains("功耗") && !html.contains("100.00%"));
        initial.ingest(
            parse(r#"{"at":13000,"power_uw":4678000,"sensors":{"cpu_thermal":48000}}"#).unwrap(),
        );
        assert!(page(&initial, Band::Five).contains("4.7 W"));
    }

    #[test]
    fn phone_lists_the_gateway_and_only_links_to_authorized_bandwidth() {
        let board = board();
        let clients = board.clients();
        let render_phone = |bandwidth| {
            render(&Scene {
                board: &board,
                ui: &Ui {
                    narrow: true,
                    bandwidth,
                    ..Ui::default()
                },
                clients: &clients,
                zh: true,
                events: false,
                probes: false,
            })
        };
        let limited = render_phone(false);
        assert!(limited.contains(">192.0.2.1</a>") && limited.contains("?view=details"));
        assert!(limited.contains("无线覆盖") && limited.contains("网络活动"));
        assert!(!limited.contains(BANDWIDTH));
        assert!(render_phone(true).contains(BANDWIDTH));
    }

    #[test]
    fn one_band_drives_both_the_ruler_and_quality_counts() {
        let board = board();
        let five = page(&board, Band::Five);
        assert!(five.contains("iPhone · -47 dBm") && five.contains("本频段覆盖良好"));
        let two = page(&board, Band::Two);
        assert!(!two.contains("iPhone · -47 dBm") && two.contains("暂无信号样本"));
    }
}
