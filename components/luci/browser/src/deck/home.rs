//! The first page: the router and its uplink at the left, traffic, active
//! devices and the air at the right.

use super::draw::{self, Quality};
use super::hardware::sensor;
use super::state::{Band, Client, list, num, strings, text};
use super::view::{NONE, Scene, address, empty, or_none, speed};
use crate::html::escape;
use std::fmt::Write as _;

/// Probe name, tile text and tile colour. Lettered tiles, not trademarks.
const PROBES: [(&str, &str, &str, &str); 7] = [
    ("gateway", "网关", "GW", "#64748b"),
    ("baidu", "百度", "度", "#2f5bea"),
    ("bilibili", "哔哩哔哩", "哔", "#ec6a96"),
    ("wechat", "微信", "微", "#22a75a"),
    ("github", "GitHub", "G", "#57606a"),
    ("cloudflare", "Cloudflare", "C", "#ea7c23"),
    ("google", "Google", "G", "#4c7ff0"),
];

fn latency(scene: &Scene<'_>) -> String {
    if !scene.probes {
        return String::new();
    }
    let mut out = format!(
        r#"<section class="dk-block"><h3>{}<small>{}</small></h3><div class="dk-probes">"#,
        scene.t("Latency", "延迟"),
        scene.t("measured by the router", "由路由器实测")
    );
    for (id, zh, letter, color) in PROBES {
        let name = if scene.zh || id != "gateway" {
            zh
        } else {
            "Gateway"
        };
        let result = scene.board.latency.iter().find(|(key, _)| key == id);
        let (class, value) = match result {
            None if scene.board.latency.is_empty() => ("wait", "···".to_owned()),
            None => continue,
            Some((_, None)) => ("weak", scene.t("timeout", "超时").to_owned()),
            Some((_, Some(ms))) => (
                match ms {
                    ..60. => "good",
                    60.0..200. => "fair",
                    _ => "weak",
                },
                if *ms < 10. {
                    format!("{ms:.1} ms")
                } else {
                    format!("{ms:.0} ms")
                },
            ),
        };
        let _ = write!(
            out,
            r#"<div class="dk-probe-tile" title="{name}"><i style="background:{color}">{letter}</i><span>{name}</span><b class="dk-q {class}">{value}</b></div>"#
        );
    }
    out.push_str("</div></section>");
    out
}

fn rail(scene: &Scene<'_>) -> String {
    let board = scene.board;
    let base = board.base();
    let ports = board.ports();
    let up = ports.iter().filter(|p| p.up()).count();
    let radios = board.radios();
    let online = scene.online().count();
    let kpi = |act: &str, value: String, label: &str| {
        format!(
            r#"<button type="button" data-act="view:{act}"><b>{value}</b><span>{label}</span></button>"#
        )
    };
    let mut out = format!(
        r#"<aside class="dk-side"><div class="dk-model" data-model data-keep></div><h2 class="dk-host">{}<small>{}</small></h2><p class="dk-dim dk-center">{} {}</p><div class="dk-kpis">{}{}{}{}</div>"#,
        escape(text(base, "host")),
        escape(text(base, "model")),
        scene.t("Up", "已运行"),
        or_none(num(board.live(), "uptime").map(|n| scene.duration(n))),
        kpi(
            "hardware",
            format!("{up}/{}", ports.len()),
            scene.t("Ports", "网口")
        ),
        kpi(
            "radio",
            radios.iter().filter(|r| r.up).count().to_string(),
            scene.t("Radios", "射频")
        ),
        kpi("clients", online.to_string(), scene.t("Clients", "终端")),
        kpi(
            "hardware",
            or_none(board.connections().map(|(n, _)| draw::count(n))),
            scene.t("Sessions", "连接")
        ),
    );
    if let Some(wan) = board.uplink() {
        let port = ports.iter().find(|p| p.name == text(wan, "dev"));
        let state = wan.get("up") == Some(&crate::json::Json::Bool(true));
        let v6: Vec<_> = list(base, "interfaces")
            .iter()
            .flat_map(|row| strings(row, "prefix"))
            .collect();
        let first = |key| strings(wan, key).first().map(|a| escape(address(a)));
        let _ = write!(
            out,
            r#"<section class="dk-block"><h3><span class="dk-dot {}"></span>{} <small>{} · {}</small></h3><dl class="dk-facts">{}{}{}{}{}</dl></section>"#,
            if state { "good" } else { "weak" },
            escape(&text(wan, "name").to_uppercase()),
            escape(&text(wan, "proto").to_uppercase()),
            or_none(port.and_then(|p| p.speed).map(|n| speed(n as f64))),
            scene.row("IPv4", &or_none(first("ip4"))),
            scene.row(
                scene.t("IPv6 prefix", "IPv6 前缀"),
                &v6.first().map_or(NONE.into(), |p| escape(p))
            ),
            scene.row(scene.t("Gateway", "网关"), &escape(text(wan, "gw4"))),
            scene.row(
                "DNS",
                &or_none(strings(wan, "dns").first().map(|d| escape(d)))
            ),
            scene.row(
                scene.t("Connected", "已连接"),
                &or_none(num(wan, "uptime").map(|n| scene.duration(n)))
            ),
        );
    }
    out.push_str(&latency(scene));
    let load = |percent: Option<f64>| {
        percent.map_or(NONE.to_owned(), |p| {
            format!(
                "{}{p:.0}%",
                draw::meter(p, if p > 85. { "weak" } else { "" })
            )
        })
    };
    let memory = board.memory().map(|(used, total)| used / total * 100.);
    let _ = write!(
        out,
        r#"<section class="dk-block"><h3>{}</h3><dl class="dk-facts dk-metered">{}{}{}</dl></section></aside>"#,
        scene.t("System", "系统"),
        scene.row(scene.t("Processor", "处理器"), &load(board.processor())),
        scene.row(scene.t("Memory", "内存"), &load(memory)),
        scene.row(
            scene.t("Temperature", "温度"),
            &sensor(scene, "cpu_thermal")
        ),
    );
    out
}

fn ago(scene: &Scene<'_>, seconds: f64) -> String {
    if seconds < 100. {
        format!("-{seconds:.0} {}", scene.t("s", "秒"))
    } else {
        format!("-{:.1} {}", seconds / 60., scene.t("min", "分钟"))
    }
}

fn traffic(scene: &Scene<'_>) -> String {
    let series = scene.board.series("wan");
    let now = series.map(|s| s.last()).unwrap_or_default();
    let peak = series.map_or((0., 0.), |s| s.peak());
    let span = draw::span(series);
    let points = series.map(|s| draw::window(s, span)).unwrap_or_default();
    let value = |bits: f64, class: &str, arrow: &str, label: &str, peak: f64| {
        let (n, unit) = draw::rate(bits);
        format!(
            r#"<div class="dk-now {class}"><span>{arrow} {label}</span><b>{n}<small>{unit}</small></b><em>{} {}</em></div>"#,
            scene.t("peak", "峰值"),
            draw::short(peak)
        )
    };
    let title = if text(scene.board.base(), "scope") == "ports" {
        scene.t("Port traffic", "网口流量")
    } else {
        scene.t("Internet traffic", "外网流量")
    };
    let chart = if points.len() > 1 {
        draw::mirror(&points, span, "wan")
    } else {
        format!(
            r#"<div class="dk-chart dk-wait">{}</div>"#,
            scene.t("Collecting the first samples…", "正在采集首批数据…")
        )
    };
    format!(
        r#"<section class="dk-panel dk-traffic"><div class="dk-hd"><h3>{title}</h3>{}{}</div>{chart}<div class="dk-ft"><span>{}</span><span>{}</span><span>{}</span></div></section>"#,
        value(now.down, "down", "↓", scene.t("Download", "下载"), peak.0),
        value(now.up, "up", "↑", scene.t("Upload", "上传"), peak.1),
        ago(scene, span),
        ago(scene, span / 2.),
        scene.t("now", "现在"),
    )
}

fn tile(scene: &Scene<'_>, client: &Client) -> String {
    let down = client.rate.map(|r| r.down);
    let up = client.rate.map(|r| r.up);
    let badge = if client.band == Band::Wired && !client.via.is_empty() {
        escape(&client.via.to_uppercase())
    } else {
        client.band.name().to_owned()
    };
    format!(
        r#"<button type="button" class="dk-tile" data-key="{mac}" data-act="client:{mac}">{}<strong>{}</strong><small>{badge}{}</small><span class="dk-flow">{}</span></button>"#,
        client.kind.art(),
        scene.name(client),
        client
            .signal
            .map_or(String::new(), |s| format!(" · {s} dBm")),
        scene.flow(up, down),
        mac = escape(&client.mac),
    )
}

/// Devices moving data now, then those which moved the most.
fn busiest<'a>(scene: &'a Scene<'_>) -> Vec<&'a Client> {
    let mut all: Vec<_> = scene.online().collect();
    let live = |c: &Client| {
        c.rate
            .map_or(0., |r| r.down + r.up)
            // Background chatter should not reorder the tiles each poll.
            .max(200_000.)
    };
    let total = |c: &Client| c.total.map_or(0., |(d, u)| d + u);
    all.sort_by(|a, b| {
        live(b)
            .total_cmp(&live(a))
            .then_with(|| total(b).total_cmp(&total(a)))
    });
    all
}

fn air(scene: &Scene<'_>) -> String {
    let mut out = format!(
        r#"<section class="dk-panel"><div class="dk-hd"><h3>{}</h3><a href="?view=radio" data-act="view:radio">{}</a></div>"#,
        scene.t("Wi-Fi experience", "无线体验"),
        scene.t("Radios", "射频详情")
    );
    let radios = scene.board.radios();
    if radios.is_empty() {
        out.push_str(&empty(scene.t("No radio reported", "没有读到无线信息")));
    }
    for radio in &radios {
        let levels: Vec<_> = scene
            .clients
            .iter()
            .filter(|c| c.via == radio.dev)
            .filter_map(|c| c.signal)
            .map(Quality::of)
            .collect();
        let count = |q| levels.iter().filter(|l| **l == q).count();
        let bar: String = [Quality::Good, Quality::Fair, Quality::Weak]
            .into_iter()
            .filter(|q| count(*q) > 0)
            .map(|q| format!(r#"<i class="{}" style="flex:{}"></i>"#, q.class(), count(q)))
            .collect();
        let _ = write!(
            out,
            r#"<div class="dk-air"><div><b>{}</b><span>CH {} · {} MHz</span><strong>{}<small> {}</small></strong></div><div class="dk-stack">{bar}</div><p>{} {} · {} {} · {} {}</p></div>"#,
            radio.band.name(),
            or_none(radio.channel.map(|c| c.to_string())),
            radio.width,
            levels.len(),
            scene.t("clients", "台"),
            scene.grade(Quality::Good),
            count(Quality::Good),
            scene.grade(Quality::Fair),
            count(Quality::Fair),
            scene.grade(Quality::Weak),
            count(Quality::Weak),
        );
    }
    out.push_str("</section>");
    out
}

/// Every wireless client as a dot on one axis from -90 to -30 dBm.
pub fn density(scene: &Scene<'_>) -> String {
    let mut out = format!(
        r#"<section class="dk-panel"><div class="dk-hd"><h3>{}</h3><small>dBm</small></div><div class="dk-density"><div class="dk-scale"></div>"#,
        scene.t("Signal strength", "信号强度分布")
    );
    let mut stations: Vec<_> = scene
        .online()
        .filter_map(|c| Some((c, c.signal?)))
        .collect();
    stations.sort_by_key(|(_, signal)| *signal);
    if stations.is_empty() {
        out.push_str(&empty(scene.t("No wireless client", "当前没有无线终端")));
    }
    let mut lanes = [-1000i64; 5];
    for (client, signal) in &stations {
        let lane = lanes
            .iter()
            .position(|last| signal - last >= 7)
            .unwrap_or(lanes.len() - 1);
        lanes[lane] = *signal;
        let _ = write!(
            out,
            r#"<button type="button" class="dk-blip {}" data-key="{mac}" data-act="client:{mac}" style="left:{:.1}%;--lane:{lane}" title="{} · {signal} dBm">{}</button>"#,
            Quality::of(*signal).class(),
            ((signal + 90) as f64 / 60. * 100.).clamp(2., 98.),
            scene.name(client),
            client.kind.art(),
            mac = escape(&client.mac),
        );
    }
    out.push_str(r#"<div class="dk-marks"><span>-90</span><span>-75</span><span>-60</span><span>-45</span><span>-30</span></div></div></section>"#);
    out
}

fn table(scene: &Scene<'_>, top: &[&Client]) -> String {
    let mut out = format!(
        r#"<section class="dk-panel"><div class="dk-hd"><h3>{}</h3><a href="?view=clients" data-act="view:clients">{}</a></div><div class="dk-table dk-top">"#,
        scene.t("Top clients", "流量排行"),
        scene.t("All clients", "全部终端")
    );
    for client in top.iter().take(6) {
        let _ = write!(
            out,
            r#"<div class="dk-row" data-key="{mac}" data-act="client:{mac}"><span class="dk-who">{}<span><b>{}</b><small>{}</small></span></span>{}<span class="dk-live">{}</span><span class="dk-sum">{}</span></div>"#,
            client.kind.art(),
            scene.name(client),
            escape(&client.ip),
            draw::bars(scene.board.series(&format!("sta:{}", client.mac))),
            scene.flow(client.rate.map(|r| r.up), client.rate.map(|r| r.down)),
            or_none(client.total.map(|(d, u)| draw::bytes(d + u))),
            mac = escape(&client.mac),
        );
    }
    out.push_str("</div></section>");
    out
}

pub fn render(scene: &Scene<'_>) -> String {
    let top = busiest(scene);
    let tiles: String = top.iter().take(8).map(|c| tile(scene, c)).collect();
    let tiles = if tiles.is_empty() {
        empty(scene.t("No client is online", "当前没有在线终端"))
    } else {
        format!(r#"<div class="dk-tiles">{tiles}</div>"#)
    };
    format!(
        r#"<div class="dk dk-home">{}<div class="dk-main">{}<section class="dk-panel"><div class="dk-hd"><h3>{}<small>{} {}</small></h3><a href="?view=topology" data-act="view:topology">{}</a></div>{tiles}</section><div class="dk-pair">{}{}</div>{}</div></div>"#,
        rail(scene),
        traffic(scene),
        scene.t("Active clients", "活跃终端"),
        scene.online().count(),
        scene.t("online", "台在线"),
        scene.t("Topology", "看拓扑图"),
        air(scene),
        density(scene),
        table(scene, &top),
    )
}
