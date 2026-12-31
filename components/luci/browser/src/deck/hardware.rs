//! Ports and hardware: the drawn router, every physical port,
//! and what the board can report about itself.

use super::draw;
use super::state::{Band, Port, list, num, number, text};
use super::view::{NONE, Scene, address, empty, or_none, speed, strings_of};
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

pub fn selected<'a>(scene: &Scene<'_>, ports: &'a [Port]) -> Option<&'a Port> {
    ports
        .iter()
        .find(|p| p.name == scene.ui.port)
        .or_else(|| ports.iter().find(|p| p.up() && scene.board.is_wan(p)))
        .or_else(|| ports.iter().find(|p| p.up()))
        .or_else(|| ports.first())
}

fn role(scene: &Scene<'_>, port: &Port) -> String {
    if scene.board.is_wan(port) {
        return scene.t("Internet", "外网").to_owned();
    }
    match port.networks.as_slice() {
        [] => scene.t("Unassigned", "未分配").to_owned(),
        [net] if net == "lan" => scene.t("LAN", "内网").to_owned(),
        _ => escape(&port.networks.join(" · ")),
    }
}

/// Only show a host as the far end of a cable when it has the port to itself.
fn peer(scene: &Scene<'_>, port: &Port) -> String {
    match port.carrier {
        Some(false) => return scene.t("Disconnected", "未接入").to_owned(),
        None => return scene.t("Unknown", "状态未知").to_owned(),
        Some(true) => {}
    }
    if scene.board.is_wan(port)
        && let Some(wan) = scene.board.uplink()
    {
        let address = ["gw4", "gw6"]
            .into_iter()
            .map(|k| text(wan, k))
            .find(|v| !v.is_empty());
        return match address {
            Some(ip) => format!("{} {}", scene.t("Gateway", "上级网关"), escape(ip)),
            None => escape(&text(wan, "proto").to_uppercase()),
        };
    }
    let mut hosts = scene
        .online()
        .filter(|c| c.band == Band::Wired && c.via == port.name);
    let Some(first) = hosts.next() else {
        return scene.t("Connected", "已连接").to_owned();
    };
    match hosts.count() {
        0 => format!("{}{}", first.kind.art(), scene.name(first)),
        others => format!("{} {}", others + 1, scene.t("devices", "台设备")),
    }
}

/// A LAN port receives a device's upload. The WAN port sends it on.
fn flow(scene: &Scene<'_>, port: &Port) -> String {
    if !port.up() {
        return NONE.to_owned();
    }
    let Some(rate) = scene.board.rate(&scene.board.port_series_key(&port.name)) else {
        return NONE.to_owned();
    };
    let (up, down) = if scene.board.is_wan(port) {
        (rate.up, rate.down)
    } else {
        (rate.down, rate.up)
    };
    format!(
        r#"<span class="dk-flow">{}</span>"#,
        scene.flow(Some(up), Some(down))
    )
}

fn link(scene: &Scene<'_>, port: &Port) -> String {
    if port.carrier == Some(false) {
        return scene.t("Disconnected", "未连接").to_owned();
    }
    let Some(mbps) = port.speed.filter(|_| port.up()) else {
        return NONE.to_owned();
    };
    let duplex = match port.full_duplex {
        Some(true) => scene.t("Full", "全双工"),
        Some(false) => scene.t("Half", "半双工"),
        None => "",
    };
    format!("{} {duplex}", speed(mbps as f64))
}

fn table(scene: &Scene<'_>, ports: &[Port], open: Option<&Port>) -> String {
    if ports.is_empty() {
        return String::new();
    }
    let up = ports.iter().filter(|p| p.up()).count();
    let mut out = format!(
        r#"<section class="dk-panel dk-links"><div class="dk-hd"><h3>{}</h3><small>{up}/{} {}</small></div><div class="dk-table dk-ports"><div class="dk-head"><span>{}</span><span>{}</span><span>{}</span><span>{}</span><span>{}</span></div>"#,
        scene.t("Physical links", "物理网口链路详情"),
        ports.len(),
        scene.t("ports online", "口在线"),
        scene.t("Port", "端口"),
        scene.t("Role and peer", "角色与对端"),
        scene.t("Link", "协商速率"),
        scene.t("Live rate", "实时速率"),
        scene.t("Errors / drops", "错包 / 丢包"),
    );
    for port in ports {
        let faults = port.counters.errors;
        let dropped = port.counters.dropped;
        let _ = write!(
            out,
            r#"<button type="button" class="dk-row{}" data-key="{name}" data-act="port:{name}" aria-pressed="{}"><b class="dk-jack">{}</b><span class="dk-peer"><b>{}</b><span>{}</span></span><span class="dk-speed">{}</span><span class="dk-live">{}</span><span data-title="{}" class="{}">{} / {}</span></button>"#,
            if port.carrier == Some(false) {
                " off"
            } else {
                ""
            },
            open.is_some_and(|p| p.name == port.name),
            escape(&port.name.to_uppercase()),
            role(scene, port),
            peer(scene, port),
            link(scene, port),
            flow(scene, port),
            scene.t("Errors / drops", "错包 / 丢包"),
            if faults.is_some_and(|n| n > 0.) || dropped.is_some_and(|n| n > 0.) {
                "dk-q fair"
            } else {
                "dk-dim"
            },
            or_none(faults.map(draw::tally)),
            or_none(dropped.map(draw::tally)),
            name = escape(&port.name),
        );
    }
    out.push_str("</div></section>");
    out
}

/// Touch targets next to the chart when the table is on the next screen.
fn jacks(scene: &Scene<'_>, ports: &[Port], open: Option<&Port>) -> String {
    if open.is_none() || !super::model::supported(scene.board.base()) {
        return String::new();
    }
    let mut out = format!(
        r#"<div class="dk-jacks" role="group" aria-label="{}">"#,
        scene.t("Select a port", "选择网口")
    );
    for port in ports {
        let name = escape(&port.name.to_uppercase());
        let label = match port.carrier {
            Some(false) => scene.t("Down", "未接入").to_owned(),
            Some(true) => port.speed.map_or_else(
                || scene.t("Up", "已连接").to_owned(),
                |mbps| {
                    if mbps >= 1000 {
                        format!("{}G", mbps as f64 / 1000.)
                    } else {
                        format!("{mbps}M")
                    }
                },
            ),
            None => NONE.to_owned(),
        };
        let _ = write!(
            out,
            r#"<button type="button" data-key="{key}" data-act="port:{key}" data-link="{}" aria-pressed="{}">{name}<i aria-hidden="true"></i><small>{label}</small></button>"#,
            port.up(),
            open.is_some_and(|p| p.name == port.name),
            key = escape(&port.name),
        );
    }
    out.push_str("</div>");
    out
}

fn detail(scene: &Scene<'_>, port: &Port) -> String {
    let key = scene.board.port_series_key(&port.name);
    let series = scene.board.series(&key);
    let span = draw::span(series);
    let label = scene.t("Port traffic", "端口流量趋势");
    let mut out = format!(
        r#"<div class="dk-port"><div class="dk-inspect"><b>{}</b><span>{}</span><span>{}</span></div>"#,
        escape(&port.name.to_uppercase()),
        peer(scene, port),
        flow(scene, port)
    );
    let points = series.map(|s| draw::window(s, span)).unwrap_or_default();
    if port.up()
        && let Some(latest) = scene.board.rate(&key)
    {
        let reverse = !scene.board.is_wan(port);
        let peak = draw::peak(&points);
        let (up, down) = if reverse {
            (peak.down, peak.up)
        } else {
            (peak.up, peak.down)
        };
        let _ = write!(
            out,
            r#"<div class="dk-trend"><span>{label}</span><span>{}</span><span class="dk-flow">{}</span></div>{}{}"#,
            scene.t("Peak", "峰值"),
            scene.flow(Some(up), Some(down)),
            draw::throughput(span, &escape(&key), label, reverse),
            draw::time_axis(
                scene.board.chart_time(latest.at),
                span,
                2,
                scene.t("Now", "现在")
            )
        );
    } else {
        let message = if port.up() {
            scene.t("Waiting for the next sample…", "等待下一次采样…")
        } else {
            scene.t(
                "No traffic samples available for this port",
                "该端口暂无流量采样",
            )
        };
        let _ = write!(out, r#"<div class="dk-wait">{message}</div>"#);
    }
    let _ = write!(
        out,
        r#"<div class="dk-counter"><span>{}</span><span>{} {}</span></div></div>"#,
        link(scene, port),
        scene.t("Since boot", "开机累计"),
        or_none(port.counters.bytes.map(draw::bytes))
    );
    out
}

fn heat(scene: &Scene<'_>) -> String {
    let board = scene.board;
    let sensors = [
        ("cpu_thermal", "CPU"),
        ("mt7915_phy0", scene.t("2.4 GHz radio", "2.4G 射频")),
        ("mt7915_phy1", scene.t("5 GHz radio", "5G 射频")),
    ];
    let available: Vec<_> = sensors
        .into_iter()
        .filter(|(key, _)| board.temperature(key).is_some())
        .collect();
    let power = board.watts();
    if available.is_empty() && power.is_none() {
        return String::new();
    }
    let active = available
        .iter()
        .find(|(key, _)| *key == scene.ui.sensor)
        .or_else(|| available.first());
    let mut values = String::new();
    for &(key, label) in &available {
        let _ = write!(
            values,
            r#"<button type="button" data-act="sensor:{key}" aria-pressed="{}"><span>{label}</span><b>{}</b></button>"#,
            active.is_some_and(|&(id, _)| id == key),
            sensor(scene, key)
        );
    }
    if let Some(watts) = power {
        let _ = write!(
            values,
            r#"<div><span>{}</span><b>{watts:.1} W</b></div>"#,
            scene.t("Power", "功耗")
        );
    }
    let mut graph = String::new();
    if let Some(&(id, label)) = active
        && let Some(series) = board.series(&format!("temp:{id}"))
    {
        let span = draw::span(Some(series));
        let points = draw::window(series, span);
        let (low, high) = points
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| {
                (l.min(p.down), h.max(p.down))
            });
        // Keep small sensor fluctuations in perspective, with labelled bounds.
        let lower = ((low + high) * 0.5 - 5.).min(low - 1.).floor();
        let upper = ((low + high) * 0.5 + 5.).max(high + 1.).ceil();
        let _ = write!(
            graph,
            r#"<div class="dk-thermogram"><div class="dk-therm-axis"><span>{upper:.0}°C</span><span>{lower:.0}°C</span></div><div class="dk-chart" data-chart="temp:{id}" data-span="{span}" role="img" aria-label="{label} · {}">{}<i class="dk-probe" hidden></i><output class="dk-tip" hidden></output></div>{}</div>"#,
            scene.t("Temperature trend", "温度趋势"),
            draw::temperature(&points, span, lower, upper),
            draw::time_axis(
                board.chart_time(series.last().at),
                span,
                2,
                scene.t("Now", "现在")
            )
        );
    }
    let title = match (available.is_empty(), power.is_some()) {
        (true, _) => scene.t("Power", "功耗"),
        (_, true) => scene.t("Temperature and power", "温度与功耗"),
        _ => scene.t("Temperature", "散热与温度"),
    };
    format!(
        r#"<section class="dk-panel dk-thermal"><div class="dk-hd"><h3>{title}</h3></div><div class="dk-heats">{values}</div>{graph}</section>"#
    )
}

fn load(scene: &Scene<'_>) -> String {
    let board = scene.board;
    let live = board.live();
    let mut out = format!(
        r#"<section class="dk-panel dk-compute"><div class="dk-hd"><h3>{}</h3><small>{} {}</small></div><div class="dk-cores">"#,
        scene.t("CPU and memory", "算力与内存"),
        scene.t("CPU usage", "总负载"),
        or_none(board.processor().map(|v| format!("{v:.1}%")))
    );
    let cores = board.cores();
    for n in 0..list(live, "cores").len() {
        let load = cores.get(n).copied();
        let _ = write!(
            out,
            r#"<div><div class="dk-counter"><span>Core {n}</span><b>{}</b></div>{}</div>"#,
            or_none(load.map(|v| format!("{v:.1}%"))),
            load.map(|v| draw::meter(v, if v > 85. { "weak" } else { "" }))
                .unwrap_or_default(),
        );
    }
    out.push_str("</div>");
    if let Some((used, total)) = board.memory() {
        let percent = used / total * 100.;
        let _ = write!(
            out,
            r#"<div class="dk-ram"><div class="dk-counter"><b>{}</b><span>{} / {} ({percent:.0}%)</span></div>{}</div>"#,
            scene.t("System memory", "系统内存"),
            draw::bytes(used),
            draw::bytes(total),
            draw::meter(percent, if percent > 85. { "weak" } else { "good" }),
        );
    }
    out.push_str(r#"<div class="dk-counter">"#);
    if let Some((active, max)) = board.connections() {
        let _ = write!(
            out,
            "<span>{} <b>{}</b> / {}</span>",
            scene.t("Conntrack", "活动连接追踪"),
            draw::count(active),
            draw::count(max)
        );
    }
    if let Some(uptime) = num(live, "uptime") {
        let _ = write!(
            out,
            "<span>{} <b>{}</b></span>",
            scene.t("Uptime", "连续运行"),
            scene.duration(uptime)
        );
    }
    out.push_str("</div>");
    let loads = list(live, "load");
    if !loads.is_empty() {
        out.push_str(r#"<div class="dk-averages">"#);
        for (minutes, value) in [1, 5, 15].into_iter().zip(loads) {
            if let Some(value) = number(Some(value)) {
                let _ = write!(
                    out,
                    "<div>{minutes} {}<b>{:.2}</b></div>",
                    scene.t("min load", "分钟负载"),
                    value / 65536.
                );
            }
        }
        out.push_str("</div>");
    }
    out.push_str("</section>");
    out
}

/// OpenWrt reports these filesystems in KiB and memory in bytes.
fn storage(scene: &Scene<'_>) -> String {
    let mut cards = String::new();
    for (key, en, zh) in [
        ("root", "Flash (writable)", "可写闪存"),
        ("tmp", "RAM disk", "内存盘"),
    ] {
        let Some(fs) = scene.board.live().get(key) else {
            continue;
        };
        let (Some(used), Some(total)) = (num(fs, "used"), num(fs, "total").filter(|t| *t > 0.))
        else {
            continue;
        };
        let percent = used / total * 100.;
        let _ = write!(
            cards,
            r#"<div><div class="dk-counter"><b>{}</b><span>{percent:.0}%</span></div>{}<small>{} / {}</small></div>"#,
            scene.t(en, zh),
            draw::meter(percent, if percent > 85. { "weak" } else { "" }),
            draw::bytes(used * 1024.),
            draw::bytes(total * 1024.),
        );
    }
    if cards.is_empty() {
        return cards;
    }
    format!(r#"<div class="dk-storage">{cards}</div>"#)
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
    if ours {
        add(
            scene.t("Processor", "处理器"),
            "2 × Cortex-A53 1.3 GHz".into(),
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
    add(scene.t("Kernel", "内核"), escape(text(base, "kernel")));
    add(scene.t("Target", "平台"), escape(text(base, "target")));
    format!(
        r#"<section class="dk-panel"><div class="dk-hd"><h3>{}</h3></div><dl class="dk-facts dk-wide">{rows}</dl>{}</section>"#,
        scene.t("Platform and storage", "平台规格与存储"),
        storage(scene)
    )
}

fn networks(scene: &Scene<'_>) -> String {
    let rows: String = list(scene.board.base(), "interfaces")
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
    if rows.is_empty() {
        return String::new();
    }
    format!(
        r#"<section class="dk-panel dk-interfaces"><div class="dk-hd"><h3>{}</h3></div><div class="dk-nets">{rows}</div></section>"#,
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
    let open = selected(scene, &ports);
    let board = scene.board.base();
    let cpu = if super::model::supported(board) {
        "MediaTek MT7981B"
    } else {
        text(board, "soc")
    };
    let subtitle = [cpu, text(board, "release")]
        .into_iter()
        .filter(|v| !v.is_empty())
        .map(escape)
        .collect::<Vec<_>>()
        .join(" / ");
    let inspect = open.map_or_else(
        || empty(scene.t("No physical port data", "暂无物理端口数据")),
        |port| detail(scene, port),
    );
    format!(
        r#"<div class="dk dk-hardware"><div class="dk-device"><section class="dk-stage"><h2>{}</h2><p>{subtitle}</p><div class="dk-model big" data-model data-keep></div>{}{}{inspect}</section><div class="dk-stackv">{}{}</div></div><div class="dk-specs">{}{}</div>{}</div>"#,
        escape(text(board, "model")),
        angles(scene),
        jacks(scene, &ports, open),
        table(scene, &ports, open),
        heat(scene),
        load(scene),
        platform(scene),
        networks(scene),
    )
}

#[cfg(test)]
mod tests {
    use super::super::{
        state::{Board, tests::board},
        view::Ui,
    };
    use super::*;
    use crate::json::parse;

    fn page(board: &Board, port: &str, sensor: &str) -> String {
        render(&Scene {
            board,
            clients: &board.clients(),
            ui: &Ui {
                view: "hardware".into(),
                port: port.into(),
                sensor: sensor.into(),
                ..Ui::default()
            },
            zh: true,
            events: false,
            probes: false,
        })
    }

    #[test]
    fn port_chart_and_port_table_agree_on_both_sides_of_the_router() {
        let board = board();
        let wan = page(&board, "", "");
        assert!(wan.contains(r#"data-chart="dev:wan""#));
        assert!(!wan.contains("data-reverse"));
        assert!(wan.contains("↑ 500K") && wan.contains("↓ 1.00M"));
        let lan = page(&board, "lan2", "");
        assert!(lan.contains(r#"data-chart="dev:lan2""#) && lan.contains("data-reverse"));
        assert!(lan.contains("↑ 4.00K") && lan.contains("↓ 12.0K"));
        assert!(lan.contains("半双工") && lan.contains("3 / 7"));
        assert!(!page(&board, "lan3", "").contains(r#"data-chart="dev:lan3""#));
    }

    #[test]
    fn sockets_follow_the_case_even_when_the_api_returns_lan_first() {
        let html = page(&board(), "lan2", "");
        let selector = html
            .split_once("dk-jacks")
            .unwrap()
            .1
            .split_once("</div>")
            .unwrap()
            .0;
        let order = selector
            .split("data-act=\"port:")
            .skip(1)
            .map(|s| s.split_once('"').unwrap().0)
            .collect::<Vec<_>>();
        assert_eq!(order, ["wan", "lan2", "lan3"]);
        assert!(selector.contains(r#"data-act="port:lan2" data-link="true" aria-pressed="true""#));
        assert!(selector.contains("100M") && selector.contains("未接入"));
    }

    #[test]
    fn resources_distinguish_unsampled_cpu_idle_cores_and_missing_storage() {
        let mut state = Board::default();
        state.ingest(parse(super::super::state::tests::FULL).unwrap());
        let first = page(&state, "", "");
        assert!(first.contains("Core 0</span><b>—"));
        assert!(first.contains("600 B / 1000 B (60%)"));
        assert!(first.contains("100 KB / 1000 KB"));
        let live = page(&board(), "", "");
        assert!(live.contains("Core 0</span><b>50.0%"));
        assert!(live.contains("Core 1</span><b>0.0%"));
        assert!(!live.contains("dk-storage"));
    }

    #[test]
    fn sensor_choice_tracks_only_present_channels_and_absence_is_not_zero() {
        let mut board = board();
        let id = "mt7915_phy1";
        let html = page(&board, "wan", id);
        assert!(html.contains(r#"data-chart="temp:cpu_thermal""#));
        assert!(!html.contains("风扇") && !html.contains("转速") && !html.contains("功耗"));
        board.ingest(parse(r#"{"at":15000,"devices":{"wan":[319000,148500]},"sensors":{"cpu_thermal":56000,"mt7915_phy1":42980},"power_uw":4810000}"#).unwrap());
        let html = page(&board, "wan", id);
        assert!(html.contains(r#"data-chart="temp:mt7915_phy1""#) && html.contains("4.8 W"));
        assert!(html.contains("状态未知") && html.contains("— / —"));
        assert!(!html.contains("全双工") && !html.contains("0 / 0"));
    }
}
