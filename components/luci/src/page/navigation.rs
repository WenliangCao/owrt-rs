use super::{Node, Page, ROOT, escape, icon, icons::BRAND};
use std::fmt::Write as _;

const OVERVIEW: &str = "admin/status/overview";

fn ordered(node: &Node) -> Vec<&Node> {
    let mut items: Vec<_> = node
        .children
        .iter()
        .filter(|item| item.visible() && !item.title().is_empty())
        .collect();
    items.sort_by_key(|item| item.order());
    items
}

fn allowed(menu: &Node, path: &str) -> bool {
    menu.resolve(path, true).is_some_and(|route| {
        route.allowed && matches!(route.node.action("type"), Some("template" | "view"))
    })
}

fn url(path: &str) -> String {
    let query = if path == OVERVIEW {
        "?view=overview"
    } else {
        ""
    };
    format!("{ROOT}/{}{query}", escape(path))
}

fn current(active: bool) -> &'static str {
    if active {
        r#" aria-current="page""#
    } else {
        ""
    }
}

impl Page<'_> {
    pub(super) fn theme_button(&self) -> String {
        let label = self.label("Toggle light and dark mode", "切换深浅主题");
        format!(
            r#"<button id="lx-mode" type="button" title="{label}" aria-label="{label}">{}{}</button>"#,
            icon("moon"),
            icon("sun")
        )
    }

    fn search_pages(&self, menu: &Node, node: &Node, path: &str, category: &str, out: &mut String) {
        let title = self.t(node.title());
        if matches!(node.action("type"), Some("view" | "template")) && allowed(menu, path) {
            let _ = write!(
                out,
                r#"<a href="{}">{}<span>{title}</span><small>{category}</small></a>"#,
                url(path),
                icon(&node.name)
            );
        }
        for child in ordered(node) {
            self.search_pages(
                menu,
                child,
                &format!("{path}/{}", child.name),
                &format!("{category} / {title}"),
                out,
            );
        }
    }

    fn links(&self, menu: &Node, path: &str, dashboard: bool) -> (String, String) {
        let mut links = String::new();
        let mut results = String::new();
        let Some(admin) = menu
            .children
            .iter()
            .find(|node| node.name == "admin" && node.visible())
        else {
            return (links, results);
        };
        if allowed(menu, OVERVIEW) {
            let name = self.label("Dashboard", "仪表盘");
            let link = format!(
                r#"<a href="{ROOT}/{OVERVIEW}" title="{name}"{}>{}<span>{name}</span></a>"#,
                current(dashboard),
                icon("dashboard")
            );
            links.push_str(&link);
            results.push_str(&link);
        }
        for group in ordered(admin) {
            let base = format!("admin/{}", group.name);
            let name = self.t(group.title());
            let mut children = String::new();
            for child in ordered(group) {
                let target = format!("{base}/{}", child.name);
                self.search_pages(menu, child, &target, &name, &mut results);
                if !allowed(menu, &target) {
                    continue;
                }
                let active = !dashboard
                    && (path == target
                        || path
                            .strip_prefix(&target)
                            .is_some_and(|suffix| suffix.starts_with('/')));
                let _ = write!(
                    children,
                    r#"<a href="{}"{}>{}<span>{}</span></a>"#,
                    url(&target),
                    current(active),
                    icon(&child.name),
                    self.t(child.title())
                );
            }
            let glyph = icon(&group.name);
            if !children.is_empty() {
                let open = if path.split('/').nth(1) == Some(group.name.as_str()) {
                    " open"
                } else {
                    ""
                };
                let _ = write!(
                    links,
                    r#"<details{open}><summary title="{name}" aria-label="{name}">{glyph}<span>{name}</span></summary><div>{children}</div></details>"#
                );
            } else if (base == "admin/logout" && group.action("type") == Some("function"))
                || allowed(menu, &base)
            {
                let _ = write!(
                    links,
                    r#"<a href="{}" title="{name}"{}>{glyph}<span>{name}</span></a>"#,
                    url(&base),
                    current(path == base)
                );
                if base != "admin/logout" {
                    self.search_pages(menu, group, &base, "", &mut results);
                }
            }
        }
        (links, results)
    }

    pub(super) fn navigation(
        &self,
        menu: &Node,
        path: &str,
        title: &str,
        dashboard: bool,
        out: &mut String,
    ) {
        let nav = self.label("Navigation", "导航");
        let search = self.label("Search menu…", "搜索菜单…");
        let close = self.t("Close");
        let fold = self.label("Collapse sidebar", "折叠侧栏");
        let expand = self.label("Expand sidebar", "展开侧栏");
        let empty = self.label("No matching pages", "没有匹配的页面");
        let (links, results) = self.links(menu, path, dashboard);
        let title = self.t(title);
        let symbol = if dashboard {
            "dashboard"
        } else {
            path.rsplit('/').next().unwrap_or("")
        };
        let glass = icon("search");
        let cross = icon("close");
        let _ = write!(
            out,
            r#"<dialog id="lx-drawer" aria-label="{nav}"></dialog>
<nav id="lx-sidebar" aria-label="{nav}">
<div class="lx-brand" title="{}">{BRAND}<span>LxinWrt</span><button id="lx-close" type="button" aria-label="{close}">{cross}</button></div>
<div id="topmenu">{links}</div>
<div class="lx-tools">{}<button id="lx-fold" type="button" title="{fold}" data-fold="{fold}" data-expand="{expand}" aria-label="{fold}" aria-expanded="true" aria-controls="topmenu">{}</button></div></nav>
<dialog id="lx-palette" aria-label="{search}"><form method="dialog">{glass}<input id="lx-query" type="search" autocomplete="off" aria-label="{search}" placeholder="{search}" autofocus><button aria-label="{close}">Esc</button></form>
<div id="lx-results">{results}<p hidden>{empty}</p></div></dialog>
<div id="lx-bar"><button type="button" id="lx-menu" aria-label="{expand}" aria-controls="lx-drawer" aria-haspopup="dialog">{}</button>
<strong>{}<span>{title}</span></strong><button id="lx-search" type="button" aria-label="{search}" aria-haspopup="dialog">{glass}<span>{search}</span><kbd>⌘K</kbd></button>
<div id="indicators">"#,
            escape(self.host),
            self.theme_button(),
            icon("panel"),
            icon("menu"),
            icon(symbol)
        );
    }
}
