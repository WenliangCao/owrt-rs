//! Links always come from the installed menu. Both the traversal and the
//! resolved target must be visible, including for aliases and nested tabs.
use crate::cgi::ROOT;
use crate::menu::Node;
use crate::page::{Page, escape};
use std::fmt::Write as _;

const MODULES: [(&str, &str); 9] = [
    ("Network overview", "网络概览"),
    ("Network", "网络接口"),
    ("Real-time graphs", "实时监控"),
    ("Wireless", "无线与射频"),
    ("Logs", "系统日志"),
    ("Security", "安全与策略"),
    ("Diagnostics", "诊断与运维"),
    ("Gateway settings", "网关设置"),
    ("Log out", "退出"),
];

fn group(path: &str) -> usize {
    let mut p = path.split('/').skip(1);
    match (p.next(), p.next()) {
        (Some("status"), Some("overview")) => 0,
        (Some("status"), Some("realtime")) => 2,
        (Some("network"), Some("wireless")) | (Some("status"), Some("channel_analysis")) => 3,
        (Some("status"), Some("logs")) => 4,
        (Some("status"), Some("nftables" | "iptables")) | (Some("network"), Some("firewall")) => 5,
        (Some("status"), Some("processes")) | (Some("network"), Some("diagnostics")) => 6,
        (Some("logout"), _) => 8,
        (Some("network" | "status"), _) => 1,
        _ => 7,
    }
}

// All line drawings use a common 16-unit grid.
fn icon(i: usize) -> String {
    let d = match i {
        0 => "M1.5 7.5 8 1.7l6.5 5.8M3 6.5v7h3.5V9h3v4.5H13v-7",
        1 => "M6 2h4v3H6zM1 11h5v3H1zM10 11h5v3h-5zM8 5v3M3.5 11V8h9v3",
        2 => "M2 3h12v9H2zM1 14h14M4 8h2l1-3 2 5 1-2h2",
        3 => "M1 6q7-7 14 0M3.5 8.5q4.5-4.5 9 0M6 11q2-2 4 0M8 13.5h.1",
        4 => "M2 8a6 6 0 1 1 2 4.5M1 4v4h4M8 4.5V8l2.5 2",
        5 => "M2.5 3 8 1l5.5 2v4Q13 12 8 15 3 12 2.5 7zM5.5 8l1.7 1.7 3.3-3.4",
        6 => "M2 13a7 7 0 1 1 12 0H2zM8 10l3-5M3 8h1M7 4h1M12 8h1",
        7 => {
            "M6 2.7 6.6 1h2.8l.6 1.7 1.3.7 1.8-.2 1.4 2.4-1.2 1.5v1.8l1.2 1.5-1.4 2.4-1.8-.2-1.3.7-.6 1.7H6.6L6 13.3l-1.3-.7-1.8.2-1.4-2.4 1.2-1.5V7.1L1.5 5.6l1.4-2.4 1.8.2zM10.4 8a2.4 2.4 0 1 1-4.8 0 2.4 2.4 0 0 1 4.8 0"
        }
        8 => "M8 2H2v12h6M6 8h9m-3-3 3 3-3 3",
        9 => "M11 6.5a4.5 4.5 0 1 1-9 0 4.5 4.5 0 1 1 9 0M10 10l4 4",
        10 => "M8 1.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 1 0 0-13M8 2v12m2-11v10m2-9v8m1.5-6.5v5",
        12 => {
            "M4.5 7L11 3.5M4.5 9l6.5 3.5 M5 8a2 2 0 1 1-4 0 2 2 0 1 1 4 0M15 3a2 2 0 1 1-4 0 2 2 0 1 1 4 0M15 13a2 2 0 1 1-4 0 2 2 0 1 1 4 0"
        }
        13 => "M3 3h10v8H3zM1 14h14",
        14 => "M4 8a3 3 0 1 1 6 0 3 3 0 0 1-6 0M10 8h5m-1 0v2m-2-2v2",
        15 => "M2 4.5 8 1l6 3.5v7L8 15l-6-3.5zM2 4.5 8 8l6-3.5M8 8v7M5 2.75l6 3.5",
        16 => "M5 2h6v3h3v9H2V5h3zM5 5h6M5 9h6M5 12h4",
        17 => "M8 1v6M4.5 3.5A6 6 0 1 0 11.5 3.5",
        18 => "M2 2h12v12H2zM5 6l2 2-2 2M9 10h2",
        19 => "M3 8h10M2 4h12M4 12h8M5 3v2m5 2v2m-3 2v2",
        20 => "M2 14 14 2M6 2h8v8",
        _ => "M2 2h4.5v4.5H2zm7.5 0H14v4.5H9.5zM2 9.5h4.5V14H2zm7.5 0H14V14H9.5z",
    };
    format!(
        r#"<svg aria-hidden="true" viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round" stroke-linecap="round"><path d="{d}"/></svg>"#
    )
}

fn page_icon(path: &str) -> String {
    icon(match path.rsplit('/').next().unwrap_or_default() {
        "sshkeys" | "password" | "repokeys" => 14,
        "package-manager" => 15,
        "flash" | "mounts" | "startup" => 16,
        "reboot" => 17,
        "uhttpd" | "dropbear" => 18,
        "forwards" | "snats" => 20,
        "dhcp" | "network" | "switch" => 1,
        "nftables" | "zones" | "ipsets" => 5,
        "routes" | "routesj" | "rules" | "dns" => 19,
        "crontab" => 4,
        _ => 7,
    })
}

fn collect(menu: &Node, node: &Node, base: &str, links: &mut [Vec<(String, String)>]) {
    let mut children: Vec<_> = node
        .children
        .iter()
        .filter(|n| n.visible() && !n.title().is_empty())
        .collect();
    children.sort_by_key(|n| n.order());
    for child in children {
        let path = format!("{base}/{}", child.name);
        let action = child.action("type");
        let page = matches!(action, Some("view" | "template"))
            || (action == Some("function") && path == "admin/logout");
        if page && menu.resolve(&path, true).is_some_and(|r| r.allowed) {
            links[group(&path)].push((path.clone(), child.title().into()));
        }
        collect(menu, child, &path, links);
    }
}

impl Page<'_> {
    pub(crate) fn label<'a>(&self, en: &'a str, zh: &'a str) -> &'a str {
        if self.lang.lang.starts_with("zh") {
            zh
        } else {
            en
        }
    }
    pub(crate) fn theme_button(&self) -> String {
        let label = self.label("Toggle light and dark mode", "切换明暗主题");
        format!(
            r#"<button id="mode" type="button" aria-label="{label}" title="{label}">{}</button>"#,
            icon(10)
        )
    }
    pub(crate) fn navigation(&self, menu: &Node, path: &str, out: &mut String) -> String {
        let mut links: [Vec<(String, String)>; MODULES.len()] = Default::default();
        if let Some(admin) = menu
            .children
            .iter()
            .find(|n| n.name == "admin" && n.visible())
        {
            collect(menu, admin, "admin", &mut links);
        }
        links[1].sort_by_key(|(url, _)| url != "admin/network/network");
        let current = links
            .iter()
            .position(|items| items.iter().any(|(url, _)| url == path));
        let search = self.label("Search", "搜索");
        let title = self.label("Main navigation", "主导航");
        let mut rail = format!(r#"<nav id="rail" aria-label="{title}">"#);
        let mut tabs = String::new();
        let mut secondary = String::new();
        let mut quick = String::new();
        let mut palette = String::new();
        let mut logout = String::new();
        let mut mobile = 0;
        for (i, items) in links.iter().enumerate() {
            let Some((url, _)) = items.first() else {
                continue;
            };
            let label = self.label(MODULES[i].0, MODULES[i].1);
            let active = if Some(i) == current {
                r#" aria-current="true""#
            } else {
                ""
            };
            let class = if i < 7 && mobile < 4 {
                mobile += 1;
                "quick"
            } else if i == 7 {
                "settings"
            } else {
                ""
            };
            let _ = write!(
                rail,
                r#"<a href="{ROOT}/{}" class="{class}" data-group="{i}" aria-label="{label}"{active}>{}<span>{label}</span></a>"#,
                escape(url),
                icon(i)
            );
            if i != 8 {
                let _ = write!(
                    quick,
                    r#"<a href="{ROOT}/{}">{}{label}</a>"#,
                    escape(url),
                    icon(i)
                );
            }
            if let Some((url, _)) = items.iter().find(|(u, _)| u == "admin/status/overview") {
                for (tab, name, drawing) in [
                    ("topology", self.label("Topology", "网络拓扑"), 12),
                    ("clients", self.label("Clients", "终端设备"), 13),
                ] {
                    let class = if tab == "clients" {
                        mobile += 1;
                        "quick"
                    } else {
                        ""
                    };
                    let _ = write!(
                        rail,
                        r#"<a href="{ROOT}/{}?view=peers#{tab}" class="{class}" data-network-tab="{tab}" aria-label="{name}">{}<span>{name}</span></a>"#,
                        escape(url),
                        icon(drawing)
                    );
                    let _ = write!(
                        quick,
                        r#"<a href="{ROOT}/{}?view=peers#{tab}">{}{name}</a>"#,
                        escape(url),
                        icon(drawing)
                    );
                }
            }
            let side = matches!(i, 1 | 5 | 7);
            if Some(i) == current && (side || items.len() == 1) {
                let _ = write!(
                    tabs,
                    r#"<a href="{ROOT}/{}" aria-current="page">{label}</a>"#,
                    escape(url)
                );
            }
            if i == 8 {
                let _ = write!(
                    logout,
                    r#"<a id="sign-out" href="{ROOT}/{}">{}{}</a>"#,
                    escape(url),
                    icon(i),
                    self.t(&items[0].1)
                );
                continue;
            }
            let _ = write!(palette, "<section><h3>{label}</h3>");
            for (target, caption) in items {
                let url = escape(target);
                let mut text = self.t(caption);

                if target.ends_with("/routes") || target.ends_with("/routesj") {
                    let prefix = if target.starts_with("admin/status/") {
                        self.t("Status")
                    } else {
                        self.t("Network")
                    };
                    text = format!("{prefix} · {text}");
                }
                if target.contains("/attendedsysupgrade/") {
                    text = format!("{} · {text}", self.t("Attended Sysupgrade"));
                }
                let selected = if path == target {
                    r#" aria-current="page""#
                } else {
                    ""
                };
                let link = format!(r#"<a href="{ROOT}/{url}"{selected}>{text}</a>"#);
                if Some(i) == current {
                    if side {
                        let _ = write!(
                            secondary,
                            r#"<a href="{ROOT}/{url}"{selected}>{}{text}</a>"#,
                            page_icon(target)
                        );
                    } else if items.len() > 1 {
                        tabs.push_str(&link);
                    }
                }
                palette.push_str(&link);
            }
            palette.push_str("</section>");
        }
        let _ = write!(
            rail,
            r#"<button type="button" id="launcher" aria-label="{title}">{}</button></nav>"#,
            icon(11)
        );
        let popular = self.label("Common modules", "常用模块");
        let launcher = self.label("Console", "控制台");
        let leases = self.label("DHCP clients", "DHCP 终端");
        let placeholder = self.label("Search pages and settings…", "搜索页面或设置项…");
        let close = self.t("Close");
        let empty = self.t("No matches found");
        let help = self.label(
            "↑↓ Navigate      Enter Open      Esc Close",
            "↑↓ 切换　 Enter 打开　 Esc 关闭",
        );
        let host = escape(self.host);
        let refresh = self.label("Reload page", "刷新页面");
        let _ = write!(
            out,
            r#"{rail}<dialog id="palette" aria-label="{search}"><form method="dialog"><strong id="console-title">{launcher}</strong><span id="find-icon">{}</span><button id="console-search" type="button" aria-label="{search}">{}</button><input id="find" type="search" autocomplete="off" placeholder="{placeholder}" aria-label="{search}" autofocus><button value="close" aria-label="{close}" id="close-palette"><span>ESC</span></button></form><div id="results"><section id="common"><h3>{popular}</h3>{quick}</section><section id="find-clients" hidden><h3>{leases}</h3></section>{palette}<p hidden>{empty}</p></div>{logout}<small>{help}</small></dialog>
        <div id="bar"><button id="reload" aria-label="{refresh}" title="{refresh}"><b>R</b><span>{host}</span></button><nav id="modules">{tabs}</nav><span id="host">{host}</span><div id="indicators"><button id="search" type="button" aria-label="{search}" aria-haspopup="dialog" title="{search} (⌘K / /)">{}</button>{}"#,
            icon(9),
            icon(9),
            icon(9),
            self.theme_button()
        );
        if secondary.is_empty() {
            return String::new();
        }
        let placeholder = self.label("Search settings", "搜索设置项");
        format!(
            r#"<nav id="sections">{}<input id="filter-pages" type="search" autocomplete="off" placeholder="{placeholder}" aria-label="{placeholder}">{secondary}<p hidden>{empty}</p></nav>"#,
            icon(9)
        )
    }
}

#[cfg(test)]
#[path = "navigation_tests.rs"]
mod tests;
