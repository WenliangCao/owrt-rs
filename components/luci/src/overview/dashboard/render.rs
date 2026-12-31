use super::{Call, Json, Network, Node, Session, ports, read_links, read_live};
use crate::bus::object;
use crate::page::{Page, escape, icon};
use std::fmt::Write as _;

fn panel(glyph: &str, title: &str, id: &str, action: &str) -> String {
    format!(
        r#"<section class="lx-card"><header>{}<h2>{title}</h2>{action}</header><div id="{id}"></div></section>"#,
        icon(glyph)
    )
}

pub(crate) fn render(
    page: &Page<'_>,
    bus: &mut impl Call,
    session: &Session,
    board: &Json,
    menu: &Node,
) -> String {
    let net = Network::read(bus, session);
    let known = ports::known(bus, session);
    let live = read_live(bus, session, &net, &known);
    let links = read_links(bus, session, &net, &known, menu);
    let state = object([("live", live), ("links", links)])
        .to_compact()
        .replace('<', r"\u003c");
    let board = if session.permits(bus, "system", "board") {
        board
    } else {
        &Json::Null
    };
    let text = |key| {
        board
            .get(key)
            .and_then(Json::as_str)
            .filter(|value| !value.is_empty())
    };
    let name = escape(text("model").unwrap_or_else(|| page.label("Router", "路由器")));
    let host = escape(text("hostname").unwrap_or_else(|| page.label("Router", "路由器")));
    let release = board
        .get("release")
        .and_then(|release| release.get("description"))
        .and_then(Json::as_str);
    let kernel = text("kernel").map(|version| format!("Linux {version}"));
    let version = escape(
        &release
            .into_iter()
            .chain(kernel.as_deref())
            .collect::<Vec<_>>()
            .join(" · "),
    );
    let refresh = page.label("Refresh dashboard", "刷新仪表盘");
    let live = page.label("Live", "实时");
    let pause = page.label("Pause live updates", "暂停实时刷新");
    let resume = page.label("Resume live updates", "恢复实时刷新");
    let filter = page.label("Filter device / IP / MAC…", "筛选设备 / IP / MAC…");
    let search = format!(
        r#"<input id="lx-client-search" type="search" autocomplete="off" aria-label="{filter}" placeholder="{filter}">"#
    );
    let mut cards = String::new();
    for (glyph, label, id, badge) in [
        (
            "traffic",
            page.label("Live traffic", "实时流量"),
            "lx-flow",
            "",
        ),
        ("cpu", "CPU", "lx-cpu", ""),
        ("memory", page.label("Memory", "内存"), "lx-ram", ""),
        (
            "clients",
            page.label("Online clients", "在线终端"),
            "lx-online",
            "LAN",
        ),
    ] {
        let _ = write!(
            cards,
            r#"<article id="{id}" class="lx-card lx-hero-card"><header>{}<h2>{label}</h2><span class="lx-pill" data-badge>{badge}</span></header>
<strong data-value>—</strong><div data-directions hidden><span class="lx-pill good" data-rx></span><span class="lx-pill warm" data-tx></span></div><small data-meta></small><div class="lx-chart" data-chart aria-hidden="true"></div></article>"#,
            icon(glyph)
        );
    }
    let muted = page.label("Paused", "已暂停");
    let failed = page.label("Refresh failed", "刷新失败");
    let action = format!(
        r#"<button id="lx-live" type="button" class="lx-pill good" aria-label="{pause}" aria-pressed="false" title="{pause}" data-on="{live}" data-off="{muted}" data-pause="{pause}" data-resume="{resume}" data-error="{failed}">{live}</button>"#
    );
    format!(
        r#"<section id="lx-dashboard" data-host="{host}">
<div class="lx-dash-heading"><div><h1>{name}</h1><p>{version}</p></div><div class="lx-dash-actions">{action}<button id="lx-refresh" type="button" aria-label="{refresh}" title="{refresh}">{}</button></div></div>
<noscript><p class="alert-message warning">{}</p><p><a href="?view=overview">{}</a></p></noscript>
<div class="lx-hero-grid">{cards}</div>
<div class="lx-middle">{}{}</div>{}{}</section>
<script type="application/json" id="lx-initial">{state}</script>"#,
        icon("refresh"),
        page.t("JavaScript required!"),
        page.t("Overview"),
        panel(
            "topology",
            page.label("Network topology", "网络拓扑"),
            "lx-map",
            r#"<span class="lx-pill good" id="lx-map-count"></span>"#
        ),
        panel(
            "network",
            page.label("Network information", "网络信息"),
            "lx-network",
            ""
        ),
        panel(
            "ports",
            page.label("Physical ports", "物理网口"),
            "lx-ports",
            ""
        ),
        panel(
            "clients",
            page.label("Clients", "终端列表"),
            "lx-clients",
            &search
        ),
    )
}
