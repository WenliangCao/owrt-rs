//! The tree from the internet to every device. Only evidence makes an edge: a
//! station list, a bridge entry on a port, or the default route. Positions are
//! computed here; the moving particles are drawn from the same edges.

use super::state::{Band, Client, Point, text};
use super::view::{NONE, Scene, Ui, address, or_none, strings_of};
use super::{draw, kind::Kind};
use crate::html::escape;
use std::collections::BTreeMap;
use std::fmt::Write as _;

const COLUMNS: [f64; 4] = [70., 330., 610., 900.];
const ROW: f64 = 100.;
const FIRST_ROW: f64 = ROW / 2. + 10.;
const GROUP_GAP: f64 = 18.;

#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub from: (f64, f64),
    pub to: (f64, f64),
    /// Bits per second towards `to` and back.
    pub down: f64,
    pub up: f64,
    pub live: bool,
}

pub struct Group<'a> {
    pub key: String,
    title: String,
    badge: &'static str,
    clients: Vec<&'a Client>,
    open: bool,
}

/// The desktop tree and the short WAN link on a phone share the same canvas.
pub struct Diagram {
    pub width: f64,
    pub height: f64,
    pub edges: Vec<Edge>,
}

struct Layout<'a> {
    diagram: Diagram,
    groups: Vec<(Group<'a>, f64)>,
    leaves: Vec<(&'a Client, f64)>,
    middle: f64,
}

fn sum<'a>(clients: impl IntoIterator<Item = &'a &'a Client>) -> Point {
    clients
        .into_iter()
        .filter_map(|c| c.rate)
        .fold(Point::default(), |a, b| Point {
            at: b.at,
            down: a.down + b.down,
            up: a.up + b.up,
        })
}

/// An offline entry or a lease without an observed port has no known link.
fn in_scope(client: &Client, band: Band) -> bool {
    client.online() && !client.via.is_empty() && client.band == band
}

fn visible(ui: &Ui, client: &Client) -> bool {
    if client.online() {
        ui.show_online
    } else {
        ui.show_offline
    }
}

/// The type view keeps direct Ethernet separate. The link view also tells
/// apart physical jacks and multiple access points on the same band.
fn bucket(scene: &Scene<'_>, client: &Client) -> (u8, String, String, &'static str) {
    let fixed =
        |rank, key: &'static str, en, zh| (rank, key.to_owned(), scene.t(en, zh).to_owned(), key);
    if !client.online() {
        return fixed(9, "offline", "Offline", "离线");
    }
    if scene.ui.by_kind {
        if client.band == Band::Wired {
            return fixed(1, "wired", "Wired (ETH)", "有线直连 (ETH)");
        }
        return match client.kind {
            Kind::Phone
            | Kind::Tablet
            | Kind::Laptop
            | Kind::Desktop
            | Kind::Watch
            | Kind::Reader => fixed(2, "personal", "Personal devices", "个人终端"),
            Kind::Television | Kind::Console | Kind::Speaker => {
                fixed(3, "media", "TV and audio", "影音与音箱")
            }
            Kind::Camera | Kind::Light | Kind::Appliance => {
                fixed(4, "smart", "Smart home", "智能家居 IoT")
            }
            _ => fixed(5, "other", "Other devices", "其他设备"),
        };
    }
    if client.band == Band::Wired {
        return (
            1,
            format!("port-{}", client.via),
            format!("{} {}", scene.t("Port", "网口"), client.via.to_uppercase()),
            "wired",
        );
    }
    let (rank, badge) = match client.band {
        Band::Six => (2, "six"),
        Band::Five => (3, "five"),
        Band::Two => (4, "two"),
        _ => (5, "wifi"),
    };
    let band = client.band.name();
    let title = match client.ssid.as_str() {
        "" if client.band == Band::Unknown => client.via.clone(),
        "" => format!("Wi-Fi {band}"),
        ssid if client.band == Band::Unknown || ssid.ends_with(band) => ssid.to_owned(),
        ssid => format!("{ssid} ({band})"),
    };
    (rank, format!("air-{}", client.via), title, badge)
}

pub fn groups<'a>(scene: &Scene<'a>) -> Vec<Group<'a>> {
    let ui = scene.ui;
    let query = ui.map_query.trim().to_lowercase();
    let mut map: BTreeMap<(u8, String), Group<'a>> = BTreeMap::new();
    for client in scene.clients {
        if !visible(ui, client)
            || ui.scope.is_some_and(|band| !in_scope(client, band))
            || (ui.active_only && !client.rate.is_some_and(|r| r.up + r.down >= 20_000.))
            || !super::clients::found(scene, client, &query)
        {
            continue;
        }
        let (rank, key, title, badge) = bucket(scene, client);
        map.entry((rank, key.clone()))
            .or_insert_with(|| Group {
                key,
                title,
                badge,
                clients: Vec::new(),
                open: true,
            })
            .clients
            .push(client);
    }
    let mut all: Vec<_> = map.into_values().collect();
    let reveal = !query.is_empty() || ui.scope.is_some() || ui.active_only || !ui.show_online;
    // Reserve the toolbar, fit margins, and one row per branch. Aim for
    // at least 85% scale before the user starts opening groups by hand.
    let mut spare =
        (ui.viewport_height - 84.) / 0.85 - FIRST_ROW - all.len() as f64 * (ROW + GROUP_GAP);
    for group in &mut all {
        let extra = (group.clients.len() - 1) as f64 * ROW;
        let fits = extra <= spare.max(0.);
        if fits {
            spare -= extra;
        }
        group.open = ui
            .expanded
            .get(&group.key)
            .copied()
            .unwrap_or(reveal || (!ui.narrow && fits));
        group
            .clients
            .sort_by_key(|c| (super::clients::numeric(&c.ip), &c.mac));
    }
    all
}

fn internet(scene: &Scene<'_>, from: (f64, f64), to: (f64, f64)) -> Edge {
    let rate = scene.board.internet_rate().unwrap_or_default();
    Edge {
        from,
        to,
        down: rate.down,
        up: rate.up,
        live: scene
            .board
            .uplink()
            .is_some_and(|row| row.get("up") == Some(&crate::json::Json::Bool(true))),
    }
}

fn layout<'a>(scene: &Scene<'a>) -> Layout<'a> {
    let groups = groups(scene);
    let width = if groups.iter().any(|g| g.open) {
        COLUMNS[3] + 100.
    } else {
        COLUMNS[2] + 115.
    };
    let mut y = FIRST_ROW;
    let mut placed = Vec::new();
    let mut leaves = Vec::new();
    let mut branches = Vec::new();
    for group in groups {
        let first = y;
        let start = leaves.len();
        if group.open {
            for client in &group.clients {
                leaves.push((*client, y));
                y += ROW;
            }
        } else {
            y += ROW;
        }
        let middle = (first + y - ROW) / 2.;
        for (client, leaf) in &leaves[start..] {
            let rate = client.rate.unwrap_or_default();
            branches.push(Edge {
                from: (COLUMNS[2], middle),
                to: (COLUMNS[3], *leaf),
                down: rate.down,
                up: rate.up,
                live: client.online(),
            });
        }
        placed.push((group, middle));
        y += GROUP_GAP;
    }
    let height = y.max(180.);
    let middle = match (placed.first(), placed.last()) {
        (Some((_, a)), Some((_, b))) => (a + b) / 2.,
        _ => height / 2.,
    };
    let mut edges = vec![internet(scene, (COLUMNS[0], middle), (COLUMNS[1], middle))];
    for (group, at) in &placed {
        let rate = sum(&group.clients);
        edges.push(Edge {
            from: (COLUMNS[1], middle),
            to: (COLUMNS[2], *at),
            down: rate.down,
            up: rate.up,
            live: group.key != "offline",
        });
    }
    edges.extend(branches);
    Layout {
        diagram: Diagram {
            width,
            height,
            edges,
        },
        groups: placed,
        leaves,
        middle,
    }
}

/// Pipe width in pixels: wider with traffic, on a scale people can compare.
pub fn girth(edge: &Edge) -> f64 {
    let bits = (edge.down + edge.up).max(1.);
    (7. + (bits.log10() - 3.).max(0.) * 2.6).clamp(7., 24.)
}

fn pipe(edge: &Edge) -> String {
    let middle = (edge.from.0 + edge.to.0) / 2.;
    format!(
        r#"<path class="{}" d="M{:.0} {:.0}C{middle:.0} {:.0} {middle:.0} {:.0} {:.0} {:.0}" stroke-width="{:.1}"/>"#,
        if edge.live { "on" } else { "off" },
        edge.from.0,
        edge.from.1,
        edge.from.1,
        edge.to.1,
        edge.to.0,
        edge.to.1,
        girth(edge)
    )
}

fn sidebar(scene: &Scene<'_>) -> String {
    let ui = scene.ui;
    let mode = if ui.by_kind { "kind" } else { "link" };
    let search = scene.t("Filter by name or IP", "筛选终端名称 / IP");
    let filtered = ui.scope.is_some()
        || !ui.show_online
        || ui.show_offline
        || ui.active_only
        || !ui.map_query.trim().is_empty();
    let mut out = format!(
        r#"<aside class="dk-side"><button type="button" class="dk-map-filters" data-act="map-filters" aria-expanded="{}" data-filtered="{filtered}"><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1 3h14M3.5 8h9M6 13h4"/></svg>{}</button><label class="dk-find"><svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="6.5" cy="6.5" r="4.5"/><path d="m10 10 4 4"/></svg><input type="search" data-input="map-query" data-keep value="{}" autocomplete="off" aria-label="{}" placeholder="{search}"></label><h3 class="dk-cap">{}</h3>{}<h3 class="dk-cap">{}</h3><div class="dk-filters">"#,
        ui.map_filters,
        scene.t("Filter", "筛选"),
        escape(&ui.map_query),
        scene.t("Filter topology clients", "筛选拓扑终端"),
        scene.t("Group by", "聚合方式"),
        scene.choice(
            "group",
            mode,
            &[
                ("kind", scene.t("By type", "按设备类型").to_owned()),
                ("link", scene.t("By link", "按链路频段").to_owned()),
            ]
        ),
        scene.t("Connection", "接入范围"),
    );
    let radios = scene.board.radios();
    for (scope, label) in [
        (None, scene.t("All devices", "全部终端")),
        (Some(Band::Six), "6 GHz"),
        (Some(Band::Five), "5 GHz"),
        (Some(Band::Two), "2.4 GHz"),
        (Some(Band::Wired), scene.t("Wired", "有线直连")),
    ] {
        let count = scene
            .clients
            .iter()
            .filter(|c| visible(ui, c) && scope.is_none_or(|band| in_scope(c, band)))
            .count();
        if let Some(band) = scope
            && count == 0
            && scope != ui.scope
        {
            let supported = if band == Band::Wired {
                scene.board.ports().iter().any(|p| !scene.board.is_wan(p))
            } else {
                radios.iter().any(|r| r.band == band)
            };
            if !supported {
                continue;
            }
        }
        let _ = write!(
            out,
            r#"<button type="button" data-act="scope:{}" aria-pressed="{}"><span>{label}</span><b>{count}</b></button>"#,
            scope.map_or("all", Band::name),
            ui.scope == scope
        );
    }
    let online = scene.online().count();
    let offline = scene.clients.len() - online;
    let _ = write!(
        out,
        r#"</div><h3 class="dk-cap">{}</h3>"#,
        scene.t("Device status", "设备状态")
    );
    for (action, checked, label, count) in [
        (
            "online",
            ui.show_online,
            scene.t("Online devices", "在线设备"),
            Some(online),
        ),
        (
            "offline",
            ui.show_offline,
            scene.t("Offline devices", "离线设备"),
            Some(offline),
        ),
        (
            "active",
            ui.active_only,
            scene.t("Active traffic only", "仅看实时活跃流量"),
            None,
        ),
    ] {
        let suffix = count.map_or_else(String::new, |v| format!(" ({v})"));
        let _ = write!(
            out,
            r#"<button type="button" class="dk-check" role="checkbox" aria-checked="{checked}" data-act="{action}">{label}{suffix}</button>"#
        );
    }
    let _ = write!(
        out,
        r#"<div class="dk-legend"><p><i class="up"></i>{}</p><p><i class="down"></i>{}</p></div></aside>"#,
        scene.t("Upload", "上行流速粒子"),
        scene.t("Download", "下行流速粒子")
    );
    out
}

const GLOBE: &str = r#"<span class="dk-globe"><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1.5 8a6.5 6.5 0 1 0 13 0 6.5 6.5 0 1 0-13 0M1.5 8h13M8 1.5c-4 3-4 10 0 13 4-3 4-10 0-13"/></svg></span>"#;

fn external_address(scene: &Scene<'_>) -> String {
    let Some(wan) = scene
        .board
        .uplink()
        .filter(|w| w.get("up") == Some(&crate::json::Json::Bool(true)))
    else {
        return scene.t("Offline", "未连接").to_owned();
    };
    strings_of(wan, "ip4")
        .or_else(|| strings_of(wan, "ip6"))
        .map_or_else(|| NONE.to_owned(), |ip| escape(address(ip)))
}

fn router(scene: &Scene<'_>) -> String {
    let base = scene.board.base();
    if super::model::supported(base) {
        super::model::Lamp::read(base).icon()
    } else {
        Kind::Router.art()
    }
}

fn badge(kind: &str) -> String {
    let path = match kind {
        "wired" => "M3 2h6v5H8v2H4V7H3zM5 4v1m2-1v1M6 9v1q0 4 4 4h3",
        "personal" => "M3 3h10v8H3zM1 13h14",
        "media" => "M2 5h12v8H2zM5 2l3 3 3-3M5 9h2m2 0h2",
        "smart" => "M1 8l7-6 7 6M3 7v7h4v-4h2v4h4V7",
        "other" => "M2 2h5v5H2zM9 2h5v5H9zM2 9h5v5H2zM9 9h5v5H9z",
        "offline" => "M2 2l12 12M4 6a5 5 0 0 0 7 7M8 1v5m3-1a5 5 0 0 1 2 5",
        _ => "M1 6q7-7 14 0M3.5 8.5q4.5-4.5 9 0M6 11q2-2 4 0M8 13.5h.1",
    };
    format!(
        r#"<span class="dk-group-icon {kind}"><svg class="dk-mark" viewBox="0 0 16 16" aria-hidden="true"><path d="{path}"/></svg></span>"#
    )
}

fn group_control(group: &Group<'_>) -> String {
    let action = if group.open { "fold" } else { "unfold" };
    format!(
        r#"data-act="{action}:{}" aria-expanded="{}""#,
        escape(&group.key),
        group.open
    )
}

fn group_rate(scene: &Scene<'_>, group: &Group<'_>) -> String {
    let rate = sum(&group.clients);
    let counted = group.clients.iter().any(|c| c.rate.is_some());
    scene.flow(counted.then_some(rate.up), counted.then_some(rate.down))
}

fn client_rate(scene: &Scene<'_>, client: &Client) -> String {
    if client.online() {
        scene.flow(client.rate.map(|r| r.up), client.rate.map(|r| r.down))
    } else {
        String::new()
    }
}

fn subtitle(client: &Client) -> String {
    let link = if !client.online() {
        String::new()
    } else if client.band == Band::Wired {
        client.via.to_uppercase()
    } else {
        client.band.name().to_owned()
    };
    let extra = client
        .signal
        .map(|dbm| format!("{dbm} dBm"))
        .unwrap_or_default();
    [client.ip.as_str(), &link, &extra]
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(escape)
        .collect::<Vec<_>>()
        .join(" · ")
}

fn streams(diagram: &Diagram) -> String {
    let mut out = format!(
        r#"<svg class="dk-pipes" width="{:.0}" height="{:.0}" aria-hidden="true">"#,
        diagram.width, diagram.height
    );
    for edge in &diagram.edges {
        out.push_str(&pipe(edge));
    }
    out.push_str(r#"</svg><canvas class="dk-water" data-water data-keep></canvas>"#);
    out
}

/// Narrow displays keep the animated WAN link, then list each branch with
/// its own expand button. Opening a branch never scales down the other text.
fn phone(scene: &Scene<'_>) -> (String, Diagram) {
    let wan = internet(scene, (16., 0.), (16., 36.));
    let status = if wan.live {
        scene.t("Online", "在线")
    } else {
        scene.t("Offline", "未连接")
    };
    let color = if wan.live { "good" } else { "" };
    let address = if wan.live {
        external_address(scene)
    } else {
        String::new()
    };
    let diagram = Diagram {
        width: 32.,
        height: 36.,
        edges: vec![wan],
    };
    let rate = scene.board.internet_rate();
    let ports = scene.board.ports();
    let mut summary = format!("{} {}", scene.online().count(), scene.t("online", "台在线"));
    if !ports.is_empty() {
        let _ = write!(
            summary,
            " · {}/{} {}",
            ports.iter().filter(|p| p.up()).count(),
            ports.len(),
            scene.t("ports", "网口")
        );
    }
    let mut out = format!(
        r#"<div class="dk dk-topology">{}<div class="dk-tree"><div class="dk-provider">{GLOBE}<span><b>{}</b><small>{address}</small></span><span class="dk-q {color}"><i class="dk-dot {color}"></i>{status}</span></div><div class="dk-uplink" data-map="whole">{}</div><button type="button" class="dk-gateway" data-act="view:hardware">{}<span><b>{}</b><small>{summary}</small></span><span class="dk-flow">{}</span></button>"#,
        sidebar(scene),
        scene.t("Internet", "互联网"),
        streams(&diagram),
        router(scene),
        escape(text(scene.board.base(), "host")),
        scene.flow(rate.map(|p| p.up), rate.map(|p| p.down)),
    );
    let groups = groups(scene);
    for group in &groups {
        let _ = write!(
            out,
            r#"<section class="dk-branch" data-key="g-{}"><button type="button" class="dk-branch-head" {}>{}<span><b>{}</b><small>{} {}</small></span><span class="dk-flow">{}</span></button>"#,
            escape(&group.key),
            group_control(group),
            badge(group.badge),
            escape(&group.title),
            group.clients.len(),
            scene.t("devices", "台设备"),
            group_rate(scene, group)
        );
        if group.open {
            for client in &group.clients {
                let _ = write!(
                    out,
                    r#"<button type="button" class="dk-branch-item" data-key="{mac}" data-act="client:{mac}">{}<span><b>{}</b><small>{}</small></span><span class="dk-flow">{}</span></button>"#,
                    client.kind.art(),
                    scene.name(client),
                    subtitle(client),
                    client_rate(scene, client),
                    mac = escape(&client.mac)
                );
            }
        }
        out.push_str("</section>");
    }
    if groups.is_empty() {
        out.push_str(&super::view::empty(
            scene.t("No matching devices", "没有匹配的终端"),
        ));
    } else {
        let (action, label) = if groups.iter().any(|g| g.open) {
            ("hide", scene.t("Collapse details", "收起明细").to_owned())
        } else {
            let count: usize = groups.iter().map(|g| g.clients.len()).sum();
            (
                "show",
                format!("{} ({count})", scene.t("Expand all", "展开全部")),
            )
        };
        let _ = write!(
            out,
            r#"<div class="dk-tree-foot"><span class="dk-up">↑ {}</span><span class="dk-down">↓ {}</span><button type="button" data-act="map-all:{action}">{label}</button></div>"#,
            scene.t("Upload", "上行"),
            scene.t("Download", "下行")
        );
    }
    out.push_str("</div></div>");
    (out, diagram)
}

pub fn render(scene: &Scene<'_>) -> (String, Diagram) {
    if scene.ui.narrow {
        return phone(scene);
    }
    let layout = layout(scene);
    let rate = scene.board.internet_rate();
    let mut out = format!(
        r#"<div class="dk dk-topology">{}<div class="dk-map" data-map="free"><div class="dk-world" data-world style="width:{:.0}px;height:{:.0}px">{}<div class="dk-node net" style="left:{}px;top:{}px">{GLOBE}<b>{}</b><small>{}</small></div><button type="button" class="dk-node hub" data-act="view:hardware" style="left:{}px;top:{}px">{}<b>{}</b><small class="dk-flow">{}</small></button>"#,
        sidebar(scene),
        layout.diagram.width,
        layout.diagram.height,
        streams(&layout.diagram),
        COLUMNS[0],
        layout.middle,
        scene.t("Internet", "互联网"),
        external_address(scene),
        COLUMNS[1],
        layout.middle,
        router(scene),
        escape(text(scene.board.base(), "host")),
        scene.flow(rate.map(|r| r.up), rate.map(|r| r.down)),
    );
    for (group, y) in &layout.groups {
        let _ = write!(
            out,
            r#"<button type="button" class="dk-node group" data-key="g-{}" {} style="left:{}px;top:{y:.0}px"><span class="dk-pill">{}<b>{}</b><i>{}</i><em>{}</em></span><small class="dk-flow">{}</small></button>"#,
            escape(&group.key),
            group_control(group),
            COLUMNS[2],
            badge(group.badge),
            escape(&group.title),
            group.clients.len(),
            if group.open { "−" } else { "+" },
            group_rate(scene, group),
        );
    }
    for (client, y) in &layout.leaves {
        let _ = write!(
            out,
            r#"<button type="button" class="dk-node leaf{}" data-key="{mac}" data-act="client:{mac}" style="left:{}px;top:{y:.0}px">{}<b>{}</b><small>{}</small><small class="dk-flow">{}</small></button>"#,
            if client.online() { "" } else { " off" },
            COLUMNS[3],
            client.kind.art(),
            scene.name(client),
            subtitle(client),
            client_rate(scene, client),
            mac = escape(&client.mac),
        );
    }
    if layout.groups.is_empty() {
        let _ = write!(
            out,
            r#"<p class="dk-no-match" style="left:{}px;top:{}px">{}</p>"#,
            COLUMNS[2],
            layout.middle,
            scene.t("No matching devices", "没有匹配的终端")
        );
    }
    let button = |act: &str, label: &str, sign: &str| {
        format!(
            r#"<button type="button" data-act="{act}" aria-label="{label}" title="{label}">{sign}</button>"#
        )
    };
    let _ = write!(
        out,
        r#"</div><div class="dk-zoom">{}{}{}</div><p class="dk-total">{}</p></div></div>"#,
        button("zoom:in", scene.t("Zoom in", "放大"), "+"),
        button("zoom:out", scene.t("Zoom out", "缩小"), "−"),
        button("zoom:fit", scene.t("Fit", "适应窗口"), "⤢"),
        or_none(rate.map(|r| format!(
            "↑ {} · ↓ {}",
            draw::rate(r.up).0 + " " + draw::rate(r.up).1,
            draw::rate(r.down).0 + " " + draw::rate(r.down).1
        ))),
    );
    (out, layout.diagram)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::state::tests::board;

    #[test]
    fn edges_follow_the_evidence_and_offline_devices_wait_for_the_switch() {
        let board = board();
        let clients = board.clients();
        let mut ui = Ui::default();
        let check = |ui: &Ui, groups: &[&str], edges: usize| {
            let scene = Scene {
                board: &board,
                clients: &clients,
                ui,
                zh: false,
                events: false,
                probes: false,
            };
            let layout = layout(&scene);
            let keys: Vec<_> = layout.groups.iter().map(|(g, _)| g.key.as_str()).collect();
            assert_eq!(keys, groups);
            assert_eq!(layout.diagram.edges.len(), edges);
            let (html, _) = render(&scene);
            assert!(!html.contains("<b>tv"));
        };
        // Internet, two groups, two devices.
        check(&ui, &["wired", "personal"], 5);
        ui.by_kind = false;
        check(&ui, &["port-lan2", "air-phy1-ap0"], 5);
        ui.expanded.insert("port-lan2".into(), false);
        check(&ui, &["port-lan2", "air-phy1-ap0"], 4);
        ui.show_offline = true;
        check(&ui, &["port-lan2", "air-phy1-ap0", "offline"], 6);
    }

    #[test]
    fn desktop_keeps_room_for_each_branch_and_honours_explicit_expansion() {
        let board = board();
        let mut clients = board.clients();
        let phone = clients.iter().find(|c| c.name == "iPhone").unwrap().clone();
        clients.extend(std::iter::repeat_n(phone, 6));
        let mut ui = Ui {
            viewport_height: 720.,
            ..Ui::default()
        };
        let leaves = |ui: &Ui| {
            layout(&Scene {
                board: &board,
                clients: &clients,
                ui,
                zh: true,
                events: false,
                probes: false,
            })
            .leaves
            .len()
        };
        assert_eq!(leaves(&ui), 1);
        ui.expanded.insert("personal".into(), true);
        assert_eq!(leaves(&ui), 8);
        ui.expanded.clear();
        ui.viewport_height = 1080.;
        assert_eq!(leaves(&ui), 8);
    }

    #[test]
    fn phone_starts_with_the_uplink_and_opens_matching_devices_in_place() {
        let board = board();
        let clients = board.clients();
        let mut ui = Ui {
            narrow: true,
            ..Ui::default()
        };
        let tree = |ui: &Ui| {
            render(&Scene {
                board: &board,
                clients: &clients,
                ui,
                zh: true,
                events: false,
                probes: false,
            })
        };
        let (html, diagram) = tree(&ui);
        assert_eq!(diagram.edges.len(), 1);
        assert!(diagram.edges[0].live);
        assert!(html.contains("展开全部 (2)"));
        assert!(!html.contains("dk-branch-item"));
        ui.expanded.insert("personal".into(), true);
        let (html, _) = tree(&ui);
        assert!(html.contains("iPhone") && html.contains("收起明细"));
        assert!(!html.contains("192.0.2.9"));
        ui.map_query = "nas".into();
        let (html, _) = tree(&ui);
        assert!(html.contains("192.0.2.9 · LAN2") && !html.contains("iPhone"));
    }

    #[test]
    fn link_scope_search_and_activity_filter_the_same_tree() {
        let board = board();
        let clients = board.clients();
        let mut ui = Ui {
            show_offline: true,
            ..Ui::default()
        };
        let names = |ui: &Ui| {
            let scene = Scene {
                board: &board,
                clients: &clients,
                ui,
                zh: true,
                events: false,
                probes: false,
            };
            layout(&scene)
                .leaves
                .into_iter()
                .map(|(c, _)| c.name.clone())
                .collect::<Vec<_>>()
        };
        ui.scope = Some(Band::Wired);
        assert_eq!(names(&ui), ["nas"]);
        ui.by_kind = true;
        ui.active_only = true;
        assert!(names(&ui).is_empty());
        ui.scope = None;
        assert_eq!(names(&ui), ["iPhone"]);
        ui.map_query = " 192.0.2.9 ".into();
        assert!(names(&ui).is_empty());
        ui.active_only = false;
        assert_eq!(names(&ui), ["nas"]);
        ui.map_query = "IPHONE".into();
        assert_eq!(names(&ui), ["iPhone"]);
        ui.show_online = false;
        ui.map_query.clear();
        assert_eq!(names(&ui), ["<b>tv"]);
        ui.expanded.insert("offline".into(), false);
        assert!(names(&ui).is_empty());
        assert!(ui.show_offline);
    }

    #[test]
    fn a_pipe_grows_with_traffic_but_stays_a_pipe() {
        let edge = |bits| Edge {
            from: (0., 0.),
            to: (1., 1.),
            down: bits,
            up: 0.,
            live: true,
        };
        assert_eq!(girth(&edge(0.)), 7.);
        assert!(girth(&edge(1e6)) < girth(&edge(1e8)));
        assert_eq!(girth(&edge(1e12)), 24.);
    }
}
