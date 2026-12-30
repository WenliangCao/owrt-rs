//! Ports and hardware: the drawn router, every physical port,
//! and what the board can report about itself.

use super::draw;
use super::state::{Band, Port, num, text};
use super::view::{NONE, Scene, address, or_none, speed, strings_of};
use crate::html::escape;
use std::fmt::Write as _;

fn celsius(value: f64) -> &'static str {
    match value {
        ..75. => "good",
        75.0..95. => "fair",
        _ => "weak",
    }
}

pub fn sensor(scene: &Scene<'_>, name: &str) -> String {
    scene.board.temperature(name).map_or(NONE.to_owned(), |t| {
        format!(r#"<span class="dk-q {}">{t:.0}°C</span>"#, celsius(t))
    })
}

fn role(scene: &Scene<'_>, port: &Port) -> String {
    let uplink = scene
        .board
        .uplink()
        .is_some_and(|wan| text(wan, "dev") == port.name);
    if uplink {
        return scene.t("Internet", "外网").to_owned();
    }
    if port.networks.is_empty() {
        scene.t("Not assigned", "未分配").to_owned()
    } else {
        escape(&port.networks.join(" · "))
    }
}

/// The far end of a cable: the provider's gateway or the devices seen there.
fn peer(scene: &Scene<'_>, port: &Port) -> String {
    if !port.up() {
        return scene.t("Not plugged in", "未插线").to_owned();
    }
    if let Some(wan) = scene.board.uplink()
        && text(wan, "dev") == port.name
    {
        return format!(
            "{} {}",
            scene.t("Upstream", "上级"),
            escape(text(wan, "gw4"))
        );
    }
    let names: Vec<_> = scene
        .clients
        .iter()
        .filter(|c| c.band == Band::Wired && c.via == port.name)
        .map(|c| scene.name(c))
        .collect();
    match names.len() {
        0 => scene.t("Connected", "已连接").to_owned(),
        1..3 => names.join("、"),
        n => format!("{n} {}", scene.t("devices", "台设备")),
    }
}

/// Up and down as a person means it: towards the internet and back. A LAN port
/// receives what its device uploads; the WAN port sends it on.
fn flow(scene: &Scene<'_>, port: &Port) -> (Option<f64>, Option<f64>) {
    let rate = scene.board.rate(&format!("dev:{}", port.name));
    let (received, sent) = (rate.map(|r| r.down), rate.map(|r| r.up));
    let uplink = scene
        .board
        .uplink()
        .is_some_and(|wan| text(wan, "dev") == port.name);
    if uplink {
        (sent, received)
    } else {
        (received, sent)
    }
}

fn table(scene: &Scene<'_>, ports: &[Port], open: Option<&Port>) -> String {
    let up = ports.iter().filter(|p| p.up()).count();
    let mut out = format!(
        r#"<section class="dk-panel"><div class="dk-hd"><h3>{}</h3><small>{up}/{} {}</small></div><div class="dk-table dk-ports"><div class="dk-head"><span>{}</span><span>{}</span><span>{}</span><span>{}</span><span>{}</span></div>"#,
        scene.t("Physical links", "物理网口链路"),
        ports.len(),
        scene.t("in use", "口在用"),
        scene.t("Port", "端口"),
        scene.t("Role and far end", "角色与对端"),
        scene.t("Link", "协商速率"),
        scene.t("Live", "实时速率"),
        scene.t("Errors", "错包 / 丢包"),
    );
    for port in ports {
        let (up, down) = flow(scene, port);
        let faults = port.counters.errors;
        let _ = write!(
            out,
            r#"<button type="button" class="dk-row{}" data-key="{name}" data-act="port:{name}" aria-pressed="{}"><span class="dk-jack {}"><i></i><b>{}</b></span><span><b>{}</b><small>{}</small></span><span>{}</span><span class="dk-live">{}</span><span class="{}">{} / {}</span></button>"#,
            if port.up() { "" } else { " off" },
            open.is_some_and(|p| p.name == port.name),
            if port.up() { "on" } else { "" },
            escape(&port.name.to_uppercase()),
            role(scene, port),
            peer(scene, port),
            match (port.up(), port.speed) {
                (true, Some(s)) => format!(
                    "<b>{}</b><small>{}</small>",
                    speed(s as f64),
                    if port.full_duplex {
                        scene.t("full duplex", "全双工")
                    } else {
                        scene.t("half duplex", "半双工")
                    }
                ),
                _ => NONE.to_owned(),
            },
            if port.up() {
                scene.flow(up, down)
            } else {
                NONE.to_owned()
            },
            if faults > 0. { "dk-q fair" } else { "dk-dim" },
            draw::tally(faults),
            draw::tally(port.counters.dropped),
            name = escape(&port.name),
        );
    }
    out.push_str("</div></section>");
    out
}

fn detail(scene: &Scene<'_>, port: &Port) -> String {
    let rate = scene.board.rate(&format!("dev:{}", port.name));
    let (received, sent) = (rate.map(|r| r.down), rate.map(|r| r.up));
    let series = scene.board.series(&format!("dev:{}", port.name));
    let span = draw::span(series);
    let points = series.map(|s| draw::window(s, span)).unwrap_or_default();
    let chart = if points.len() > 1 {
        draw::mirror(&points, span, &format!("dev:{}", escape(&port.name)))
    } else {
        format!(
            r#"<div class="dk-chart dk-wait">{}</div>"#,
            scene.t("Collecting the first samples…", "正在采集首批数据…")
        )
    };
    let split = |value: Option<f64>| {
        value.map_or(NONE.to_owned(), |v| {
            let (n, unit) = draw::rate(v);
            format!("{n}<small>{unit}</small>")
        })
    };
    format!(
        r#"<section class="dk-panel dk-port"><div class="dk-hd"><h3>{} <small>{} · {}</small></h3></div><div class="dk-nows"><div class="dk-now down"><span>↓ {}</span><b>{}</b></div><div class="dk-now up"><span>↑ {}</span><b>{}</b></div><div class="dk-now"><span>{}</span><b>{}</b></div></div>{chart}</section>"#,
        escape(&port.name.to_uppercase()),
        role(scene, port),
        peer(scene, port),
        scene.t("Received by the router", "路由器接收"),
        split(received),
        scene.t("Sent by the router", "路由器发送"),
        split(sent),
        scene.t("Transferred since boot", "开机累计"),
        draw::bytes(port.counters.rx + port.counters.tx),
    )
}

fn heat(scene: &Scene<'_>) -> String {
    let board = scene.board;
    let names = [
        ("cpu_thermal", "CPU", "CPU"),
        ("mt7915_phy0", "2.4 GHz radio", "2.4G 射频"),
        ("mt7915_phy1", "5 GHz radio", "5G 射频"),
    ];
    let tiles: String = names
        .iter()
        .filter(|(id, ..)| board.temperature(id).is_some())
        .map(|(id, en, zh)| {
            let series = board.series(&format!("temp:{id}"));
            let span = draw::span(series);
            let points = series.map(|s| draw::window(s, span)).unwrap_or_default();
            let (low, high) = points.iter().fold((200f64, 0f64), |(l, h), p| {
                (l.min(p.down), h.max(p.down))
            });
            let value = board.temperature(id).unwrap_or_default();
            format!(
                r#"<div class="dk-heat {}"><span>{}</span><b>{value:.0}<small>°C</small></b>{}</div>"#,
                celsius(value),
                scene.t(en, zh),
                // At least ten degrees tall: a flicker of one is not a trend.
                draw::line(&points, span, low.min(high - 10.) - 2., high + 2., "")
            )
        })
        .collect();
    if tiles.is_empty() {
        return String::new();
    }
    format!(
        r#"<section class="dk-panel"><div class="dk-hd"><h3>{}</h3><small>{}</small></div><div class="dk-heats">{tiles}</div></section>"#,
        scene.t("Temperature", "温度"),
        scene.t(
            "last 5 minutes · passive cooling",
            "近 5 分钟 · 无风扇被动散热"
        )
    )
}

fn load(scene: &Scene<'_>) -> String {
    let board = scene.board;
    let mut out = format!(
        r#"<section class="dk-panel"><div class="dk-hd"><h3>{}</h3><small>{} {}</small></div><div class="dk-loads">"#,
        scene.t("Load", "运行负载"),
        scene.t("up", "已运行"),
        or_none(num(board.live(), "uptime").map(|n| scene.duration(n)))
    );
    let mut bar = |label: String, value: Option<f64>, note: String| {
        let _ = write!(
            out,
            r#"<div><span>{label}</span>{}<b>{}</b><small>{note}</small></div>"#,
            draw::meter(
                value.unwrap_or_default(),
                if value.is_some_and(|v| v > 85.) {
                    "weak"
                } else {
                    ""
                }
            ),
            or_none(value.map(|v| format!("{v:.0}%"))),
        );
    };
    let cores = board.cores();
    if cores.is_empty() {
        bar("CPU".into(), None, String::new());
    }
    for (n, core) in cores.iter().enumerate() {
        bar(format!("CPU {n}"), Some(*core), "Cortex-A53".to_owned());
    }
    let memory = board.memory();
    bar(
        scene.t("Memory", "内存").into(),
        memory.map(|(u, t)| u / t * 100.),
        or_none(memory.map(|(u, t)| format!("{} / {}", draw::bytes(u), draw::bytes(t)))),
    );
    let table = board.connections();
    bar(
        scene.t("Sessions", "连接数").into(),
        table.map(|(n, max)| n / max.max(1.) * 100.),
        or_none(table.map(|(n, max)| format!("{} / {}", draw::count(n), draw::count(max)))),
    );
    for (key, en, zh) in [
        ("root", "Flash (writable)", "闪存（可写）"),
        ("tmp", "Temporary (RAM)", "临时空间（内存）"),
    ] {
        let usage = board
            .live()
            .get(key)
            .and_then(|d| Some((num(d, "used")?, num(d, "total").filter(|t| *t > 0.)?)));
        bar(
            scene.t(en, zh).into(),
            usage.map(|(u, t)| u / t * 100.),
            or_none(
                usage.map(|(u, t)| {
                    format!("{} / {}", draw::bytes(u * 1024.), draw::bytes(t * 1024.))
                }),
            ),
        );
    }
    out.push_str("</div></section>");
    out
}

/// Printed facts of the one board this image is built for.
fn platform(scene: &Scene<'_>) -> String {
    let base = scene.board.base();
    let ours = super::model::supported(base);
    let mut rows = String::new();
    let mut add = |label: &str, value: String| {
        if !value.is_empty() {
            rows.push_str(&scene.row(label, &value));
        }
    };
    add(scene.t("Model", "型号"), escape(text(base, "model")));
    if ours {
        add(
            scene.t("Processor", "处理器"),
            "MediaTek MT7981B · 2 × Cortex-A53 1.3 GHz".into(),
        );
        add(
            scene.t("Switch", "交换芯片"),
            "Airoha AN8855 · 4 × 1 GbE".into(),
        );
    } else {
        add(scene.t("Processor", "处理器"), escape(text(base, "soc")));
    }
    for radio in scene.board.radios() {
        add(
            &format!("Wi-Fi {}", radio.band.name()),
            format!(
                "{} · CH {} · {} MHz",
                escape(&radio.chip),
                or_none(radio.channel.map(|c| c.to_string())),
                radio.width
            ),
        );
    }
    add(scene.t("System", "系统"), escape(text(base, "release")));
    add(scene.t("Kernel", "内核"), escape(text(base, "kernel")));
    add(scene.t("Target", "平台"), escape(text(base, "target")));
    format!(
        r#"<section class="dk-panel"><div class="dk-hd"><h3>{}</h3><a href="?view=details">{}</a></div><dl class="dk-facts dk-wide">{rows}</dl></section>"#,
        scene.t("Platform", "平台规格"),
        scene.t("Status details", "状态详情")
    )
}

fn networks(scene: &Scene<'_>) -> String {
    let rows: String = super::state::list(scene.board.base(), "interfaces")
        .iter()
        .map(|row| {
            let up = row.get("up") == Some(&crate::json::Json::Bool(true));
            let ip = strings_of(row, "ip4")
                .or_else(|| strings_of(row, "ip6"))
                .map_or(NONE.to_owned(), |a| escape(address(a)));
            format!(
                r#"<a class="dk-net" href="/cgi-bin/luci/admin/network/network"><span class="dk-dot {}"></span><b>{}</b><span>{}</span><small>{} · {}</small></a>"#,
                if up { "good" } else { "" },
                escape(text(row, "name")),
                ip,
                escape(text(row, "proto")),
                escape(text(row, "dev")),
            )
        })
        .collect();
    format!(
        r#"<section class="dk-panel"><div class="dk-hd"><h3>{}</h3></div><div class="dk-nets">{rows}</div></section>"#,
        scene.t("Interfaces", "网络接口")
    )
}

fn angles(scene: &Scene<'_>) -> String {
    let mut out = format!(
        r#"<div class="dk-angles" role="group" aria-label="{}">"#,
        scene.t("View angle", "观察角度")
    );
    for (key, en, zh) in [
        ("front", "Front", "正面"),
        ("side", "Side", "侧面"),
        ("rear", "Rear", "背面"),
        ("top", "Top", "俯视"),
        ("reset", "Reset", "复位"),
    ] {
        let _ = write!(
            out,
            r#"<button type="button" data-act="angle:{key}">{}</button>"#,
            scene.t(en, zh)
        );
    }
    out.push_str("</div>");
    out
}

pub fn render(scene: &Scene<'_>) -> String {
    let ports = scene.board.ports();
    let open = ports
        .iter()
        .find(|p| p.name == scene.ui.port)
        .or_else(|| ports.iter().find(|p| p.up()))
        .or_else(|| ports.first());
    let chips: String = ports
        .iter()
        .map(|p| {
            format!(
                r#"<button type="button" class="dk-chip{}" data-act="port:{name}" aria-pressed="{}"><i></i>{}</button>"#,
                if p.up() { " on" } else { "" },
                open.is_some_and(|o| o.name == p.name),
                escape(&p.name.to_uppercase()),
                name = escape(&p.name)
            )
        })
        .collect();
    format!(
        r#"<div class="dk dk-hardware"><div class="dk-stage"><div class="dk-hd"><h2>{}</h2><p>{}</p></div><div class="dk-model big" data-model data-keep></div>{}<div class="dk-chips">{chips}</div></div><div class="dk-stackv">{}{}</div>{}{}{}{}</div>"#,
        escape(text(scene.board.base(), "model")),
        scene.t(
            "Select a port to see its position on the rear panel.",
            "选择网口查看它在背面的位置"
        ),
        angles(scene),
        table(scene, &ports, open),
        open.map(|p| detail(scene, p)).unwrap_or_default(),
        heat(scene),
        load(scene),
        networks(scene),
        platform(scene),
    )
}
