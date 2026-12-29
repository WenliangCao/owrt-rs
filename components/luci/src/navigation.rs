//! Links always come from the installed menu. Both the traversal and the
//! resolved target must be visible, including for aliases and nested tabs.
use crate::cgi::ROOT;
use crate::menu::Node;
use crate::page::{Page, escape};
use std::fmt::Write as _;

const MODULES: [(&str, &str); 9] = [
    ("Home", "首页"),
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
        21 => {
            "M1.5 8a6.5 6.5 0 1 0 13 0 6.5 6.5 0 1 0-13 0M1.5 8h13M8 1.5c-4 3-4 10 0 13 4-3 4-10 0-13"
        }
        22 => "M10.5 2.5 5 8l5.5 5.5",
        23 => {
            "M2.5 2h11a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1M1.5 8h13M4.5 5H6m-1.5 6H6"
        }
        24 => "M1.75 8a6.25 6.25 0 1 0 12.5 0 6.25 6.25 0 1 0-12.5 0M8 4.5V8l2.25 1.5",
        25 => "M3 2.5 8 1l5 1.5V8q0 4-5 7-5-3-5-7z",
        26 => {
            "M2 4.5h4M10.5 2.5a2 2 0 1 0 .01 4 2 2 0 0 0-.01-4M5 9.5a2 2 0 1 0 .01 4 2 2 0 0 0-.01-4M9 11.5h5"
        }
        27 => "M3 12L13 2M6 2h7v7",
        28 => "M3 3.5h10M6 3V1.5h4V3M4 4l.75 10h6.5L12 4M6.5 6v5m3-5v5",
        29 => "M4 4l8 8M4 12l8-8",
        30 => {
            "M4.5 4.5h7v7h-7zM6.7 6.7h2.6v2.6H6.7zM6 2v2.5M10 2v2.5M6 11.5V14M10 11.5V14M2 6h2.5M2 10h2.5M11.5 6H14M11.5 10H14"
        }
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
        "forwards" => 27,
        "snats" => 20,
        "network" => 21,
        "system" => 23,
        "dhcp" | "switch" => 1,
        "nftables" | "ipsets" => 5,
        "zones" => 25,
        "dns" => 26,
        "routes" | "routesj" | "rules" => 19,
        "crontab" => 24,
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

// Rank only links already resolved by collect(). Unknown plugin pages stay
// reachable under their original name, in installed menu order.
fn settings_slot(path: &str) -> (usize, u8) {
    match path {
        "admin/network/network" => (0, 0),
        "admin/network/dhcp" => (0, 1),
        "admin/network/dns" => (0, 2),
        "admin/network/routes" => (0, 3),
        "admin/network/firewall/zones" => (1, 0),
        "admin/network/firewall/forwards" => (1, 1),
        "admin/network/firewall/rules" => (1, 2),
        "admin/network/firewall/snats" => (1, 3),
        "admin/system/crontab" => (2, 0),
        "admin/system/system" => (2, 1),
        p if p.starts_with("admin/system/admin/") => (3, 0),
        p if p.starts_with("admin/system/") => (4, 0),
        _ => (5, 0),
    }
}

impl Page<'_> {
    fn settings_title<'a>(&self, path: &str, name: &'a str) -> &'a str {
        match path {
            "admin/network/network" => self.label("Interfaces · WAN / LAN", "网络接口 · WAN / LAN"),
            "admin/network/dhcp" => self.label("LAN & DHCP", "局域网与 DHCP"),
            "admin/network/dns" => self.label("Custom DNS", "自定义 DNS"),
            "admin/network/firewall/zones" => {
                self.label("Security & firewall zones", "安全与区域防火墙")
            }
            "admin/network/firewall/forwards" => self.label("Port forwarding", "端口转发"),
            "admin/system/crontab" => self.label("Scheduled tasks", "定时任务"),
            "admin/system/system" => self.label("System settings", "系统设置"),
            _ => name,
        }
    }

    fn view_title(&self, view: &str) -> &'static str {
        let (en, zh) = match view {
            "topology" => ("Topology", "拓扑图"),
            "clients" => ("Clients", "网络终端"),
            "hardware" => ("Ports & hardware", "端口与硬件"),
            "radio" => ("Radio & channels", "射频与信道"),
            "timeline" => ("Timeline", "时光机"),
            "details" => ("Status details", "状态详情"),
            _ => ("Home", "首页"),
        };
        self.label(en, zh)
    }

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
    pub(crate) fn navigation(
        &self,
        menu: &Node,
        path: &str,
        release: &str,
        out: &mut String,
    ) -> String {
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
        let launcher = self.label("Console", "控制台");
        let mut rail = format!(r#"<nav id="rail" aria-label="{title}">"#);
        let mut tabs = String::new();
        let settings = matches!(current, Some(1 | 5 | 7));
        let mut directory = Vec::new();
        let mut page_title = String::new();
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
            if i == 7 && settings {
                let _ = write!(
                    quick,
                    r##"<a href="#sections" data-console="system">{}{label}</a>"##,
                    icon(i)
                );
            } else if i != 8 {
                let index = if i == 7 { "#sections" } else { "" };
                let slot = match i {
                    1 => "network",
                    2 => "graphs",
                    3 => "radio",
                    5 => "access",
                    _ => "system",
                };
                let hint = if url == "admin/network/network" {
                    r#" data-landing="WAN / LAN""#.to_owned()
                } else if matches!(i, 1..=3) {
                    format!(r#" data-landing="{}""#, self.t(&items[0].1))
                } else {
                    String::new()
                };
                let _ = write!(
                    quick,
                    r#"<a href="{ROOT}/{}{index}" data-console="{slot}"{hint}>{}{label}</a>"#,
                    escape(url),
                    icon(i)
                );
            }
            if let Some((url, _)) = items.iter().find(|(u, _)| u == "admin/status/overview") {
                let url = escape(url);
                for (view, drawing, phone, slot) in [
                    ("topology", 12, false, "topology"),
                    ("clients", 13, true, "access"),
                    ("hardware", 30, true, "system"),
                    ("timeline", 4, false, "system"),
                ] {
                    let name = self.view_title(view);
                    let class = if phone {
                        mobile += 1;
                        "quick"
                    } else {
                        ""
                    };
                    let drawing = icon(drawing);
                    let _ = write!(
                        rail,
                        r#"<a href="{ROOT}/{url}?view={view}" class="{class}" data-deck-view="{view}" aria-label="{name}">{drawing}<span>{name}</span></a>"#
                    );
                    let _ = write!(
                        quick,
                        r#"<a href="{ROOT}/{url}?view={view}" data-console="{slot}">{drawing}{name}</a>"#
                    );
                }
                if Some(i) == current {
                    // One document serves every view; the browser shows the tabs
                    // of the open one.
                    for view in [
                        "home", "details", "topology", "clients", "hardware", "radio", "timeline",
                    ] {
                        let _ = write!(
                            tabs,
                            r#"<a href="{ROOT}/{url}?view={view}" data-deck-tab="{view}">{}</a>"#,
                            self.view_title(view)
                        );
                    }
                }
            }
            let side = matches!(i, 1 | 5 | 7);
            if Some(i) == current && i != 0 && (side || items.len() == 1) {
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
                let name = self.settings_title(target, &text);
                let alias = if name == text {
                    String::new()
                } else {
                    format!(r#" title="{name}""#)
                };
                let link = format!(r#"<a href="{ROOT}/{url}"{selected}{alias}>{text}</a>"#);
                if settings && side {
                    if path == target {
                        page_title.push_str(name);
                    }
                    directory.push((
                        settings_slot(target),
                        target,
                        name.to_owned(),
                        text,
                        selected,
                    ));
                } else if Some(i) == current && items.len() > 1 {
                    tabs.push_str(&link);
                }
                palette.push_str(&link);
            }
        }
        let expand = self.label("Expand navigation", "展开主导航");
        let _ = write!(
            rail,
            r#"<button type="button" id="launcher" aria-label="{launcher}" aria-haspopup="dialog">{}</button><button type="button" id="expand-rail" aria-label="{expand}"></button></nav>"#,
            icon(11)
        );
        let popular = self.label("Common modules", "常用模块");
        let history = self.label("Recent searches", "最近搜索");
        let forget = self.label("Clear", "清空");
        let leases = self.label("DHCP clients", "DHCP 终端");
        let global = self.label("Global search", "全局搜索");
        let pages = self.label("Pages", "页面");
        let matches = self.label("Search results", "搜索结果");
        let placeholder = self.label("Search pages and settings…", "搜索页面或设置项…");
        let close = self.t("Close");
        let clear = self.label("Clear input", "清除输入");
        let empty = self.label("No matches for “{}”", "未找到与「{}」匹配的项目");
        let hints = self.label(
            "Try a page name, module or path",
            "可尝试搜索页面名称、模块或路径",
        );
        let arrows = self.label("↑↓ Navigate", "↑↓ 切换");
        let enter = self.label("Enter Open", "Enter 打开");
        let esc = self.label("Esc Close", "Esc 关闭");
        let keys = self.label("⌘K / / Open search", "⌘K / / 随时唤起");
        let count = self.label("{} results", "共 {} 条结果");
        let host = escape(self.host);
        let refresh = self.label("Reload page", "刷新页面");
        let gateway = self.label(MODULES[7].0, MODULES[7].1);
        let (back, heading) = if settings {
            let label = self.label("Back to gateway settings", "返回网关设置");
            (
                format!(
                    r##"<a id="settings-back" href="#sections" aria-label="{label}">{}</a>"##,
                    icon(22)
                ),
                format!(
                    r#"<strong id="settings-title"><span>{page_title}</span><span>{gateway}</span></strong>"#
                ),
            )
        } else {
            (String::new(), String::new())
        };
        let paired = if current.is_some_and(|i| matches!(i, 3 | 6) && links[i].len() > 1) {
            " data-paired"
        } else {
            ""
        };
        let glass = icon(9);
        let cross = icon(29);
        let access = self.label("Security & control", "安全与管控");
        let services = self.label("Services & system", "服务与系统");
        let console_icon = icon(11);
        let _ = write!(
            out,
            r#"{rail}<dialog id="console" aria-labelledby="console-title">
        <div id="console-body"><div id="console-head"><strong id="console-title">{launcher}</strong><button id="console-search" type="button" aria-label="{global}" aria-haspopup="dialog" autofocus>{glass}</button></div>
        <div id="console-groups"><div id="console-grid"></div>
        <section><h2>{access}</h2><div id="console-access"></div></section>
        <section><h2>{services}</h2><div id="console-system"></div></section></div>{logout}</div>
        <form method="dialog" id="console-nav" aria-label="{title}"><button aria-label="{close}" title="{close}">{console_icon}</button></form></dialog>
        <dialog id="palette" aria-label="{global}">
        <form method="dialog"><span id="find-icon">{glass}</span>
        <input id="find" type="text" inputmode="search" role="combobox" aria-expanded="true" aria-autocomplete="list" aria-controls="matches" autocomplete="off" spellcheck="false" placeholder="{placeholder}" aria-label="{search}" autofocus>
        <button type="button" id="find-clear" aria-label="{clear}" hidden>{cross}</button><button value="close" aria-label="{close}" id="close-palette"><span>ESC</span>{cross}</button></form>
        <div id="results"><section id="recent" hidden><h3>{history}<button type="button" id="forget">{}{forget}</button></h3></section>
        <section id="common"><h3>{popular}</h3>{quick}</section><section id="find-clients" hidden><h3>{leases}</h3></section>
        <div id="search-pages" hidden>{palette}<i id="page-symbol">{}</i><i id="lease-symbol">{}</i><i id="recent-symbol">{}</i></div><div id="matches" role="listbox" aria-label="{matches}" hidden><div role="group" aria-label="{pages}"><h3>{pages}</h3></div><div role="group" aria-label="{leases}"><h3>{leases}</h3></div></div>
        <div id="no-results" role="status" hidden>{glass}<b data-text="{empty}"></b><span>{hints}</span></div></div>
        <small><span>{arrows}</span><span>{enter}</span><span>{esc}</span><span id="result-count" data-text="{count}" data-keys="{keys}">{keys}</span></small></dialog>
        <div id="bar">{back}<button id="reload" aria-label="{refresh}" title="{refresh}"><b>R</b><span>{host}</span>{heading}</button><nav id="modules"{paired}>{tabs}</nav><span id="host">{host}</span><div id="indicators"><button id="search" type="button" aria-label="{search}" aria-haspopup="dialog" title="{search} (⌘K / /)">{}</button>{}"#,
            icon(28),
            icon(0),
            icon(13),
            icon(24),
            glass,
            self.theme_button()
        );
        if directory.is_empty() {
            return String::new();
        }
        let placeholder = self.label("Search settings", "搜索设置项");
        let label = self.label("Gateway settings navigation", "网关设置导航");
        let empty = self.label("No matches found", "没有匹配的结果");
        let headings = [
            self.label("Network & access", "网络与接入"),
            self.label("Security & forwarding", "安全与转发"),
            self.label("Operations & system", "运维与系统"),
            self.label("Administration", "管理权限"),
            self.label("Firmware & services", "固件与服务"),
            self.label("More settings", "更多设置"),
        ];
        directory.sort_by_key(|item| item.0);
        let mut nav = format!(
            r#"<nav id="sections" aria-label="{label}" tabindex="-1">{}<input id="filter-pages" type="search" autocomplete="off" placeholder="{placeholder}" aria-label="{placeholder}"><div id="settings-list">"#,
            icon(9)
        );
        for group in directory.chunk_by(|((a, _), ..), ((b, _), ..)| a == b) {
            let ((i, _), ..) = group[0];
            let _ = write!(
                nav,
                r#"<section data-set="{i}"><h2>{}</h2><div>"#,
                headings[i]
            );
            for (_, target, name, old, selected) in group {
                let title = if name == old {
                    String::new()
                } else {
                    format!(r#" title="{old}""#)
                };
                let _ = write!(
                    nav,
                    r#"<a href="{ROOT}/{}"{selected}{title}><i>{}</i>{name}</a>"#,
                    escape(target),
                    page_icon(target)
                );
            }
            nav.push_str("</div></section>");
        }
        let release = escape(release);
        let _ = write!(
            nav,
            r#"<p hidden role="status">{empty}</p></div><small><b>{host}</b>{release}</small></nav>"#
        );
        nav
    }
}

#[cfg(test)]
#[path = "navigation_tests.rs"]
mod tests;
