//! The tree from the internet to every device. Only evidence makes an edge: a
//! station list, a bridge entry on a port, or the default route. Positions are
//! computed here; the moving particles are drawn from the same edges.

use super::draw;
use super::state::{Band, Client, Point, Presence, text};
use super::view::{NONE, Scene, address, or_none, strings_of};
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

pub fn groups<'a>(scene: &'a Scene<'_>) -> Vec<Group<'a>> {
    let offline = scene.ui.unfolded.contains("offline");
    let mut map: BTreeMap<(u8, String), Group<'a>> = BTreeMap::new();
    for client in scene.clients {
        if client.presence == Presence::Offline && !offline {
            continue;
        }
        let (rank, key, title, band) = if client.presence == Presence::Offline {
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
        group.open = if total > CROWD || group.key == "offline" {
            scene.ui.unfolded.contains(&group.key)
        } else {
            !scene.ui.folded.contains(&group.key)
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
    for group in groups {
        let first = y;
        if group.open {
            for client in &group.clients {
                leaves.push((*client, y));
                y += ROW;
            }
        } else {
            y += ROW;
        }
        let middle = (first + y - ROW) / 2.;
        placed.push((group, middle));
        y += 18.;
    }
    let height = y.max(420.);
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
        live: scene.board.uplink().is_some(),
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
        for (client, leaf) in &leaves {
            if group.open && group.clients.iter().any(|c| c.mac == client.mac) {
                let rate = client.rate.unwrap_or_default();
                edges.push(Edge {
                    from: (columns[2], *at),
                    to: (columns[3], *leaf),
                    down: rate.down,
                    up: rate.up,
                    live: client.online(),
                });
            }
        }
    }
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

fn sidebar(scene: &Scene<'_>, groups: &[(Group<'_>, f64)]) -> String {
    let mode = if scene.ui.by_kind { "kind" } else { "link" };
    let mut out = format!(
        r#"<aside class="dk-side"><h3 class="dk-cap">{}</h3>{}<h3 class="dk-cap">{}</h3><div class="dk-filters">"#,
        scene.t("Group by", "聚合方式"),
        scene.choice(
            "group",
            mode,
            &[
                ("link", scene.t("Connection", "接入方式").to_owned()),
                ("kind", scene.t("Device type", "设备类型").to_owned()),
            ]
        ),
        scene.t("Groups", "接入范围"),
    );
    for (group, _) in groups {
        let _ = write!(
            out,
            r#"<button type="button" data-act="fold:{}" aria-expanded="{}"><span>{}</span><b>{}</b></button>"#,
            escape(&group.key),
            group.open,
            escape(&group.title),
            group.clients.len()
        );
    }
    let offline = scene.clients.iter().filter(|c| !c.online()).count();
    let _ = write!(
        out,
        r#"</div><h3 class="dk-cap">{}</h3><button type="button" class="dk-check" role="switch" aria-checked="{}" data-act="offline">{} ({offline})</button><div class="dk-legend"><p><i class="up"></i>{}</p><p><i class="down"></i>{}</p><small>{}</small></div></aside>"#,
        scene.t("Devices", "设备状态"),
        scene.ui.unfolded.contains("offline"),
        scene.t("Show offline devices", "显示离线设备"),
        scene.t("Upload", "上行水流"),
        scene.t("Download", "下行水流"),
        scene.t(
            "Wider pipes and faster water mean more traffic.",
            "管子越粗、水流越快，流量越大。"
        ),
    );
    out
}

pub fn render(scene: &Scene<'_>, layout: &Layout<'_>) -> String {
    let mut out = format!(
        r#"<div class="dk dk-topology">{}<div class="dk-map" data-map="{}"><div class="dk-world" data-world style="width:{:.0}px;height:{:.0}px"><svg class="dk-pipes" width="{:.0}" height="{:.0}" aria-hidden="true">"#,
        sidebar(scene, &layout.groups),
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
    let wan = scene.board.uplink();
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
    use crate::deck::view::Ui;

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
        ui.unfolded.insert("offline".into());
        check(&ui, &["port-lan2", "air-phy1-ap0", "offline"], 6);
        ui.narrow = true;
        check(&ui, &["port-lan2", "air-phy1-ap0", "offline"], 6);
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
