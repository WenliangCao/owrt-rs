//! The tree from the internet to every device. Only evidence makes an edge: a
//! station list, a bridge entry on a port, or the default route. Positions are
//! computed here; the moving particles are drawn from the same edges.

use super::draw;
use super::state::{Band, Client, Point, text};
use super::view::{NONE, Scene, Ui, address, or_none, strings_of};
use crate::html::escape;
use std::collections::BTreeMap;
use std::fmt::Write as _;

const COLUMNS: [f64; 4] = [70., 330., 610., 900.];
/// On a phone the internet sits above the router, so the tree fits the width.
const NARROW: [f64; 4] = [58., 58., 190., 326.];
/// How far above.
const ABOVE: f64 = 120.;
const ROW: f64 = 92.;
/// More devices than this start folded into their groups.
const CROWD: usize = 14;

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
    pub title: String,
    pub band: Option<Band>,
    pub clients: Vec<&'a Client>,
    pub open: bool,
}

pub struct Layout<'a> {
    pub width: f64,
    pub height: f64,
    pub groups: Vec<(Group<'a>, f64)>,
    pub leaves: Vec<(&'a Client, f64)>,
    pub edges: Vec<Edge>,
    pub columns: [f64; 4],
    pub middle: f64,
    /// Height of the internet, which is not beside the router on a phone.
    pub sky: f64,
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

pub fn groups<'a>(scene: &'a Scene<'_>) -> Vec<Group<'a>> {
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
        let (rank, key, title, band) = if !client.online() {
            (
                9,
                "offline".to_owned(),
                scene.t("Offline", "离线").to_owned(),
                None,
            )
        } else if scene.ui.by_kind {
            (
                client.kind as u8 + 20,
                format!("kind-{}", client.kind as u8),
                scene.kind(client).to_owned(),
                None,
            )
        } else {
            match client.band {
                Band::Wired if client.via.is_empty() => (
                    8,
                    "lease".into(),
                    scene.t("Unknown link", "接入方式未知").to_owned(),
                    None,
                ),
                Band::Wired => (
                    1,
                    format!("port-{}", client.via),
                    format!("{} {}", scene.t("Port", "网口"), client.via.to_uppercase()),
                    Some(Band::Wired),
                ),
                band => (
                    match band {
                        Band::Six => 2,
                        Band::Five => 3,
                        _ => 4,
                    },
                    format!("air-{}", client.via),
                    format!("Wi-Fi {}", band.name()),
                    Some(band),
                ),
            }
        };
        map.entry((rank, key.clone()))
            .or_insert_with(|| Group {
                key,
                title,
                band,
                clients: Vec::new(),
                open: true,
            })
            .clients
            .push(client);
    }
    let total: usize = map.values().map(|g| g.clients.len()).sum();
    let mut all: Vec<_> = map.into_values().collect();
    for group in &mut all {
        group.open = if total > CROWD {
            ui.unfolded.contains(&group.key)
        } else {
            !ui.folded.contains(&group.key)
        };
        // A stable order: live rates must not shuffle the tree every poll.
        group.clients.sort_by(|a, b| {
            a.name
                .is_empty()
                .cmp(&b.name.is_empty())
                .then_with(|| a.mac.cmp(&b.mac))
        });
    }
    all
}

pub fn layout<'a>(scene: &'a Scene<'_>) -> Layout<'a> {
    let groups = groups(scene);
    let (columns, margin) = if scene.ui.narrow {
        (NARROW, 64.)
    } else {
        (COLUMNS, 130.)
    };
    let mut y = ROW / 2. + 10.;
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
                from: (columns[2], middle),
                to: (columns[3], *leaf),
                down: rate.down,
                up: rate.up,
                live: client.online(),
            });
        }
        placed.push((group, middle));
        y += 18.;
    }
    let height = if scene.ui.narrow {
        y.max(264.)
    } else {
        y.max(180.)
    };
    let middle = match (placed.first(), placed.last()) {
        (Some((_, a)), Some((_, b))) => (a + b) / 2.,
        _ => height / 2.,
    };
    let (middle, sky) = if scene.ui.narrow {
        let middle = middle.max(ABOVE + 40.);
        (middle, middle - ABOVE)
    } else {
        (middle, middle)
    };
    let wan = scene.board.rate("wan").unwrap_or_default();
    let mut edges = vec![Edge {
        from: (columns[0], sky),
        to: (columns[1], middle),
        down: wan.down,
        up: wan.up,
        live: scene
            .board
            .uplink()
            .is_some_and(|row| row.get("up") == Some(&crate::json::Json::Bool(true))),
    }];
    for (group, at) in &placed {
        let rate = sum(&group.clients);
        edges.push(Edge {
            from: (columns[1], middle),
            to: (columns[2], *at),
            down: rate.down,
            up: rate.up,
            live: group.key != "offline",
        });
    }
    edges.extend(branches);
    Layout {
        width: columns[3] + margin,
        height,
        groups: placed,
        leaves,
        edges,
        columns,
        middle,
        sky,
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

pub fn render(scene: &Scene<'_>, layout: &Layout<'_>) -> String {
    let mut out = format!(
        r#"<div class="dk dk-topology">{}<div class="dk-map" data-map="{}"><div class="dk-world" data-world style="width:{:.0}px;height:{:.0}px"><svg class="dk-pipes" width="{:.0}" height="{:.0}" aria-hidden="true">"#,
        sidebar(scene),
        if scene.ui.narrow { "whole" } else { "free" },
        layout.width,
        layout.height,
        layout.width,
        layout.height,
    );
    for edge in &layout.edges {
        out.push_str(&pipe(edge));
    }
    out.push_str(r#"</svg><canvas class="dk-water" data-water data-keep></canvas>"#);
    let base = scene.board.base();
    let wan = scene
        .board
        .uplink()
        .filter(|w| w.get("up") == Some(&crate::json::Json::Bool(true)));
    let _ = write!(
        out,
        r#"<div class="dk-node net" style="left:{}px;top:{}px"><span class="dk-globe"><svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1.5 8a6.5 6.5 0 1 0 13 0 6.5 6.5 0 1 0-13 0M1.5 8h13M8 1.5c-4 3-4 10 0 13 4-3 4-10 0-13"/></svg></span><b>{}</b><small>{}</small></div>"#,
        layout.columns[0],
        layout.sky,
        scene.t("Internet", "互联网"),
        wan.and_then(|w| strings_of(w, "ip4").or_else(|| strings_of(w, "ip6")))
            .map_or(scene.t("offline", "未连接").to_owned(), |a| escape(
                address(a)
            )),
    );
    let rate = scene.board.rate("wan");
    let _ = write!(
        out,
        r#"<button type="button" class="dk-node hub" data-act="view:hardware" style="left:{}px;top:{}px">{}<b>{}</b><small class="dk-flow">{}</small></button>"#,
        layout.columns[1],
        layout.middle,
        if super::model::supported(base) {
            super::model::Lamp::read(base).icon()
        } else {
            super::kind::Kind::Router.art()
        },
        escape(text(base, "host")),
        scene.flow(rate.map(|r| r.up), rate.map(|r| r.down)),
    );
    for (group, y) in &layout.groups {
        let rate = sum(&group.clients);
        let counted = group.clients.iter().any(|c| c.rate.is_some());
        let _ = write!(
            out,
            r#"<button type="button" class="dk-node group {}" data-key="g-{key}" data-act="fold:{key}" aria-expanded="{}" style="left:{}px;top:{y:.0}px"><span class="dk-pill"><b>{}</b><i>{}</i><em>{}</em></span><small class="dk-flow">{}</small></button>"#,
            match group.band {
                Some(Band::Wired) => "wired",
                Some(Band::Two) => "two",
                Some(_) => "five",
                None => "",
            },
            group.open,
            layout.columns[2],
            escape(&group.title),
            group.clients.len(),
            if group.open { "−" } else { "+" },
            scene.flow(counted.then_some(rate.up), counted.then_some(rate.down)),
            key = escape(&group.key),
        );
    }
    for (client, y) in &layout.leaves {
        let _ = write!(
            out,
            r#"<button type="button" class="dk-node leaf{}" data-key="{mac}" data-act="client:{mac}" style="left:{}px;top:{y:.0}px">{}<b>{}</b><small>{}</small><small class="dk-flow">{}</small></button>"#,
            if client.online() { "" } else { " off" },
            layout.columns[3],
            client.kind.art(),
            scene.name(client),
            match client.signal {
                Some(signal) if scene.ui.narrow => format!("{signal} dBm"),
                Some(signal) => format!("{} · {signal} dBm", escape(&client.ip)),
                None if client.ip.is_empty() => NONE.to_owned(),
                None => escape(&client.ip),
            },
            if client.online() {
                scene.flow(client.rate.map(|r| r.up), client.rate.map(|r| r.down))
            } else {
                String::new()
            },
            mac = escape(&client.mac),
        );
    }
    if layout.groups.is_empty() {
        let _ = write!(
            out,
            r#"<p class="dk-no-match" style="left:{}px;top:{}px">{}</p>"#,
            layout.columns[2],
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
    out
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
            assert_eq!(layout.edges.len(), edges);
            let html = render(&scene, &layout);
            assert!(!html.contains("<b>tv"));
        };
        // Internet, two groups, two devices.
        check(&ui, &["port-lan2", "air-phy1-ap0"], 5);
        ui.folded.insert("port-lan2".into());
        check(&ui, &["port-lan2", "air-phy1-ap0"], 4);
        ui.show_offline = true;
        check(&ui, &["port-lan2", "air-phy1-ap0", "offline"], 6);
        ui.narrow = true;
        check(&ui, &["port-lan2", "air-phy1-ap0", "offline"], 6);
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
        ui.folded.insert("offline".into());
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
