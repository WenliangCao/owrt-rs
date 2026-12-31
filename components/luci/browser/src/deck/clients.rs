//! Every known device with its link, signal, live rate and traffic. A row
//! opens in place to show the facts which do not fit a column.

use super::draw;
use super::radio::generation;
use super::state::{Band, Client, Presence, list, strings, text};
use super::view::{NONE, Scene, Sort, empty, or_none};
use crate::html::escape;
use crate::json::Json;
use std::fmt::Write as _;

fn matches(client: &Client, filter: &str) -> bool {
    match filter {
        "all" => true,
        "wired" => client.online() && client.band == Band::Wired,
        "5g" => client.online() && client.band == Band::Five,
        "2g" => client.online() && client.band == Band::Two,
        "fixed" => client.fixed,
        "offline" => !client.online(),
        _ => client.online(),
    }
}

pub(super) fn found(scene: &Scene<'_>, client: &Client, query: &str) -> bool {
    query.is_empty()
        || [
            client.name.as_str(),
            &client.ip,
            &client.mac,
            &client.ssid,
            &client.via,
            scene.kind(client),
        ]
        .into_iter()
        .chain(client.ip6.iter().map(String::as_str))
        .any(|field| field.to_lowercase().contains(query))
}

pub(super) fn numeric(ip: &str) -> u32 {
    ip.parse::<std::net::Ipv4Addr>().map_or(u32::MAX, u32::from)
}

fn order(list: &mut [&Client], sort: Sort) {
    let rate = |c: &Client| c.rate.map_or(-1., |r| r.down + r.up);
    let total = |c: &Client| c.total.map_or(-1., |(d, u)| d + u);
    list.sort_by(|a, b| {
        a.presence.cmp(&b.presence).then_with(|| match sort {
            Sort::Total => total(b).total_cmp(&total(a)),
            Sort::Rate => rate(b).total_cmp(&rate(a)),
            Sort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            Sort::Address => numeric(&a.ip).cmp(&numeric(&b.ip)),
            Sort::Signal => b.signal.cmp(&a.signal),
        })
    });
}

fn detail(scene: &Scene<'_>, client: &Client) -> String {
    let mut rows = String::new();
    let mut add = |label: &str, value: String| {
        if !value.is_empty() && value != NONE {
            rows.push_str(&scene.row(label, &value));
        }
    };
    add(
        "MAC",
        format!(
            "{}{}",
            escape(&client.mac),
            if client.private_mac() {
                format!("<small>{}</small>", scene.t("private address", "随机地址"))
            } else {
                String::new()
            }
        ),
    );
    add(
        "IPv6",
        client
            .ip6
            .iter()
            .map(|a| escape(a))
            .collect::<Vec<_>>()
            .join("<br>"),
    );
    if let Some((down, up)) = client.link.filter(|_| client.wireless()) {
        add(
            scene.t("Negotiated", "协商速率"),
            format!("↓ {:.0} Mbps · ↑ {:.0} Mbps", down / 1000., up / 1000.),
        );
        let streams = client
            .streams
            .map_or(String::new(), |n| format!(" · {n}×{n} MIMO"));
        let width = client
            .width
            .map_or(String::new(), |w| format!(" · {w} MHz"));
        add(
            scene.t("Mode", "无线模式"),
            format!("{}{width}{streams}", generation(&client.mode)),
        );
    }
    if let Some((signal, noise)) = client.signal.zip(client.noise) {
        add(
            scene.t("Signal to noise", "信噪比"),
            format!("{} dB", signal - noise),
        );
    }
    add(
        scene.t("Connected for", "本次在线"),
        or_none(client.since.map(|s| scene.duration(s as f64))),
    );
    add(
        scene.t("Lease", "租约剩余"),
        match client.lease {
            Some(0) => scene.t("unlimited", "永久").into(),
            Some(n) => scene.duration(n as f64),
            None => String::new(),
        },
    );
    if let Some((down, up)) = client.total {
        add(
            scene.t("Since it joined", "本次流量"),
            format!("↓ {} · ↑ {}", draw::bytes(down), draw::bytes(up)),
        );
    }
    let series = scene.board.history(client);
    let series = series.as_ref();
    let span = draw::span(series);
    let points = series.map(|s| draw::window(s, span)).unwrap_or_default();
    let chart = if points.len() > 1 {
        draw::mirror(&points, span, &format!("sta:{}", escape(&client.mac)))
    } else {
        String::new()
    };
    let base = scene.board.base();
    let mut controls = String::new();
    if client.fixed {
        controls.push_str(scene.t("Address reserved", "已固定 IP"));
    }
    if let Some(host) = list(base, "hosts")
        .iter()
        .find(|h| text(h, "mac") == client.mac)
    {
        for key in strings(host, "reserve") {
            let label = if key.starts_with("6:") {
                scene.t("Reserve IPv6", "固定 IPv6")
            } else {
                scene.t("Reserve IPv4", "固定 IPv4")
            };
            let _ = write!(
                controls,
                r#"<button type="button" class="dk-button" data-reserve="{}">{label}</button>"#,
                escape(key)
            );
        }
    }
    if client.wireless()
        && let Some(action) = list(base, "radio_actions")
            .iter()
            .find(|row| text(row, "dev") == client.via && text(row, "mac") == client.mac)
    {
        let add = if action.get("allow") == Some(&Json::Bool(true)) {
            scene.t("Add to whitelist", "加入白名单")
        } else {
            scene.t("Add to blacklist", "加入黑名单")
        };
        for (name, label) in [
            ("disconnect", scene.t("Disconnect", "断开连接")),
            ("list", add),
        ] {
            let key = text(action, name);
            if !key.is_empty() {
                let _ = write!(
                    controls,
                    r#"<button type="button" class="dk-button" data-radio="{}">{label}</button>"#,
                    escape(key)
                );
            }
        }
    }
    let links = format!(
        r#"{controls}<button type="button" class="dk-button" data-act="history:{}">{}</button>"#,
        escape(&client.mac),
        scene.t("Its timeline", "看它的上下线")
    );
    format!(
        r#"<div class="dk-more" data-key="more-{}"><dl class="dk-facts">{rows}</dl>{chart}<p>{links}</p></div>"#,
        escape(&client.mac)
    )
}

pub fn render(scene: &Scene<'_>) -> String {
    let ui = scene.ui;
    let count = |filter: &str| scene.clients.iter().filter(|c| matches(c, filter)).count();
    let filters: Vec<_> = [
        ("online", "Online", "在线"),
        ("5g", "5G", "5G"),
        ("2g", "2.4G", "2.4G"),
        ("wired", "Wired", "有线"),
        ("fixed", "Reserved", "固定 IP"),
        ("offline", "Offline", "离线"),
        ("all", "All", "全部"),
    ]
    .map(|(key, en, zh)| (key, format!("{} <i>{}</i>", scene.t(en, zh), count(key))))
    .into();
    let sorts: Vec<_> = [
        ("total", "Traffic", "累计流量"),
        ("rate", "Live rate", "实时速率"),
        ("signal", "Signal", "信号"),
        ("name", "Name", "名称"),
        ("address", "Address", "IP 地址"),
    ]
    .map(|(key, en, zh)| (key, scene.t(en, zh).to_owned()))
    .into();
    let sort = match ui.sort {
        Sort::Total => "total",
        Sort::Rate => "rate",
        Sort::Signal => "signal",
        Sort::Name => "name",
        Sort::Address => "address",
    };
    let options: String = sorts
        .iter()
        .map(|(key, label)| {
            format!(
                r#"<option value="{key}"{}>{label}</option>"#,
                if *key == sort { " selected" } else { "" }
            )
        })
        .collect();
    let wan = scene.board.internet_rate();
    let query = ui.query.trim().to_lowercase();
    let mut shown: Vec<_> = scene
        .clients
        .iter()
        .filter(|c| matches(c, &ui.filter) && found(scene, c, &query))
        .collect();
    order(&mut shown, ui.sort);
    let mut out = format!(
        r#"<div class="dk dk-clients"><div class="dk-bar">{}<input type="search" data-input="query" data-keep value="{}" placeholder="{search}" aria-label="{search}" autocomplete="off"><span class="dk-live">{}</span><select data-input="sort" data-keep aria-label="{}">{options}</select></div><div class="dk-table dk-list"><div class="dk-head"><span>{}</span><span>{}</span><span>{}</span><span>{}</span><span>{}</span><span>{}</span></div>"#,
        scene.choice("filter", &ui.filter, &filters),
        escape(&ui.query),
        scene.flow(wan.map(|r| r.up), wan.map(|r| r.down)),
        scene.t("Sort by", "排序"),
        scene.t("Client", "终端设备"),
        scene.t("Address", "IP 地址"),
        scene.t("Connected to", "接入上联"),
        scene.t("Signal", "信号体验"),
        scene.t("Live rate", "实时速率"),
        scene.t("Traffic", "累计流量"),
        search = scene.t("Search name / IP / MAC", "搜索设备名称 / IP / MAC"),
    );
    for client in &shown {
        let (via, note) = scene.via(client);
        let open = ui.open == client.mac;
        let state = match client.presence {
            Presence::Online => "good",
            Presence::Leased => "fair",
            Presence::Offline => "",
        };
        let live = if client.rate.is_some() {
            format!(
                r#"{}<span class="dk-flow">{}</span>"#,
                if client.wireless() {
                    draw::bars(scene.board.history(client).as_ref())
                } else {
                    String::new()
                },
                scene.flow(client.rate.map(|r| r.up), client.rate.map(|r| r.down))
            )
        } else {
            NONE.to_owned()
        };
        let _ = write!(
            out,
            r#"<button type="button" class="dk-row{}" data-key="{mac}" data-act="open:{mac}" aria-expanded="{open}"><span class="dk-who">{}<span><b>{}<i class="dk-dot {state}"></i></b><small>{}</small></span></span><span><b class="dk-ip">{}</b><small>{}</small></span><span><b>{via}</b><small>{note}</small></span><span>{}</span><span class="dk-live">{live}</span><span class="dk-sum">{}</span></button>"#,
            if client.online() { "" } else { " off" },
            client.kind.art(),
            scene.name(client),
            scene.kind(client),
            if client.ip.is_empty() {
                NONE.to_owned()
            } else {
                escape(&client.ip)
            },
            if client.fixed {
                scene.t("reserved", "固定 IP")
            } else {
                ""
            },
            scene.signal(client),
            client.total.map_or(NONE.to_owned(), |(down, up)| format!(
                r#"<span class="dk-up">↑ {}</span><span class="dk-down">↓ {}</span>"#,
                draw::bytes(up),
                draw::bytes(down)
            )),
            mac = escape(&client.mac),
        );
        if open {
            out.push_str(&detail(scene, client));
        }
    }
    if shown.is_empty() {
        out.push_str(&empty(scene.t("No matching client", "没有匹配的终端")));
    }
    let _ = write!(
        out,
        r#"</div><p class="dk-hint">{}</p></div>"#,
        scene.t(
            "Traffic of wireless clients is counted from when each one joined. The router keeps no counter per wired device.",
            "无线终端的累计流量从本次接入开始算；有线设备路由器不按台统计。"
        )
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::state::tests::board;
    use crate::deck::view::Ui;

    fn page(change: impl FnOnce(&mut Ui)) -> String {
        let board = board();
        let clients = board.clients();
        let mut ui = Ui::default();
        change(&mut ui);
        render(&Scene {
            board: &board,
            clients: &clients,
            ui: &ui,
            zh: true,
            events: true,
            probes: true,
        })
    }

    #[test]
    fn device_names_are_text_and_never_markup() {
        let html = page(|ui| ui.filter = "all".into());
        assert!(html.contains("&lt;b&gt;tv") && !html.contains("<b>tv"));
    }

    #[test]
    fn filters_and_search_select_rows() {
        assert!(!page(|_| {}).contains("&lt;b&gt;tv"));
        let wired = page(|ui| ui.filter = "wired".into());
        assert!(wired.contains(">nas<") && !wired.contains(">iPhone<"));
        let one = page(|ui| {
            ui.filter = "all".into();
            ui.query = " 192.0.2.21 ".into();
        });
        assert!(one.contains(">iPhone<") && !one.contains(">nas<"));
        assert!(page(|ui| ui.query = "nothing".into()).contains("没有匹配的终端"));
    }

    #[test]
    fn an_open_row_shows_the_link_details() {
        let html = page(|ui| ui.open = "02:00:00:00:00:01".into());
        assert!(html.contains("1201 Mbps") && html.contains("随机地址") && html.contains("45 dB"));
    }
}
