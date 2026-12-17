//! Server-side Bootstrap rendering. Existing CSS, images, translated strings,
//! element names and labels remain the compatibility boundary.
//! Based on the LuCI Bootstrap templates, copyright Steven Barth, David
//! Menting and Jo-Philipp Wich, Apache-2.0.

use crate::assets::{BRANCH, VERSION};
use crate::cgi::ROOT;
use crate::config::Theme;
use crate::i18n::Catalog;
use crate::menu::{Node, Route};
use std::fmt::Write as _;
use std::io::Read as _;

pub use crate::html::escape;

/// The browser assets carry no version in their names and the server
/// sends no cache headers, so a browser may keep running an old frontend
/// after an upgrade. Their size and mtime change with every staged build.
fn asset_version() -> String {
    std::fs::metadata("/www/luci-static/rs/luci_bg.wasm")
        .ok()
        .and_then(|m| {
            let secs = m
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?;
            Some(format!("{:x}-{:x}", m.len(), secs.as_secs()))
        })
        .unwrap_or_else(|| VERSION.to_owned())
}

pub struct Page<'a> {
    pub requested_path: &'a str,
    pub lang: &'a Catalog,
    pub theme: Theme,
    pub host: &'a str,
    pub recovery: bool,
}

impl Page<'_> {
    pub fn t(&self, text: &str) -> String {
        escape(self.lang.tr(text))
    }
    fn head(&self, title: &str, path: &str, class: &str) -> String {
        let (theme, dark) = self.theme.assets();
        let media = format!("/luci-static/{theme}");
        let lang = &self.lang.lang;
        let host = escape(self.host);
        let title = if title.is_empty() {
            host
        } else {
            format!("{host} | {}", self.t(title))
        };
        let path = escape(&path.replace('/', "-"));
        let asset = asset_version();
        format!(
            r#"<!DOCTYPE html>
<html lang="{lang}"{dark}>
<head>
<meta charset="utf-8">
<title>{title}</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="darkreader-lock">
<link rel="stylesheet" href="{media}/cascade.css?v={VERSION}">
<link rel="stylesheet" media="only screen and (max-device-width: 854px)" href="{media}/mobile.css?v={VERSION}">
<link rel="stylesheet" media="(prefers-color-scheme: dark)" href="/luci-static/rs/auto.css?v={asset}">
<link rel="icon" href="{media}/logo_48.png" sizes="48x48">
<link rel="icon" href="{media}/logo.svg" sizes="any">
<script type="module">import boot from '/luci-static/rs/luci.js?v={asset}'; await boot({{module_or_path: '/luci-static/rs/luci_bg.wasm?v={asset}'}});</script>
</head>
<body class="lang_{lang} {class}" data-page="{path}">"#
        )
    }

    pub fn login(&self, title: &str, invalid: bool) -> String {
        let mut html = self.head(title, "", "modal-overlay-active");
        let _ = write!(
            html,
            r#"<section hidden></section><div id="view"></div>
<div id="modal_overlay" tabindex="-1"><div class="modal login" role="dialog" aria-modal="true">
<h4>{}</h4>
<form id="login-form" method="post" class="cbi-map">
<div class="cbi-section"><div class="cbi-section-node">
<div class="cbi-value">
<label class="cbi-value-title" for="luci_username">{}</label>
<div class="cbi-value-field"><input name="luci_username" id="luci_username" type="text" autocomplete="username" value="root"></div>
</div>
<div class="cbi-value">
<label class="cbi-value-title" for="luci_password">{}</label>
<div class="cbi-value-field"><input name="luci_password" id="luci_password" type="password" autocomplete="current-password" autofocus></div>
</div>
</div></div>
</form>
<hr>"#,
            self.t("Authorization Required"),
            self.t("Username"),
            self.t("Password")
        );
        if invalid {
            let _ = write!(
                html,
                r#"<div class="alert-message error">{}</div>"#,
                self.t("Invalid username and/or password! Please try again.")
            );
        }
        let _ = write!(
            html,
            r#"<button type="submit" form="login-form" class="btn cbi-button-positive important">{}</button>
<div class="spinning" id="login-progress" hidden>{}</div>
</div></div>
</body></html>"#,
            self.t("Log in"),
            self.t("Logging in…")
        );
        html
    }

    fn warning(&self, out: &mut String, title: &str, text: &str, link: &str, label: &str) {
        let _ = write!(
            out,
            r#"<div class="alert-message warning"><h4>{}</h4><p>{}</p><div class="right"><a class="btn" href="{ROOT}/{link}">{}</a></div></div>"#,
            self.t(title),
            self.t(text),
            self.t(label)
        );
    }

    fn tabs(&self, menu: &Node, route: &Route<'_>) -> String {
        let mut node = menu;
        let mut path = String::new();
        let mut tabs = String::new();
        let mut segments = route.path.split('/').peekable();
        let mut level = 0;
        while let Some(part) = segments.next() {
            let Some(next) = node.children.iter().find(|c| c.name == part) else {
                break;
            };
            node = next;
            path.push('/');
            path.push_str(&escape(part));
            level += 1;
            if level < 3 {
                continue;
            }
            let mut children = node
                .children
                .iter()
                .filter(|c| c.visible() && !c.title().is_empty())
                .collect::<Vec<_>>();
            if children.is_empty() {
                break;
            }
            children.sort_by_key(|n| n.order());
            tabs.push_str(r#"<ul class="tabs">"#);
            for child in children {
                let class = if segments.peek() == Some(&child.name.as_str()) {
                    " active"
                } else {
                    ""
                };
                let name = escape(&child.name);
                let _ = write!(
                    tabs,
                    r#"<li class="tabmenu-item-{name} {class}"><a href="{ROOT}{path}/{name}">{}</a></li>"#,
                    self.t(child.title())
                );
            }
            tabs.push_str("</ul>");
        }
        let style = if tabs.is_empty() { "display:none" } else { "" };
        format!(r#"<div id="tabmenu" style="{style}">{tabs}</div>"#)
    }

    pub fn frame(
        &self,
        menu: &Node,
        route: &Route<'_>,
        content: &str,
        changes: &crate::changes::Review,
    ) -> String {
        self.layout(menu, Some(route), content, changes)
    }

    pub fn not_found(&self, menu: &Node) -> String {
        let path = escape(self.requested_path);
        let content = format!(
            "<h2 name=\"content\">404 {}</h2>\n<p>{}</p>\n<p>No page is registered at '/{path}'.\nIf this url belongs to an extension, make sure it is properly installed.</p>\n<tt>{}: {ROOT}/{path}</tt>",
            self.t("Not Found"),
            self.t("Sorry, the object you requested was not found."),
            self.t("Unable to dispatch"),
        );
        self.layout(menu, None, &content, &Default::default())
    }

    fn layout(
        &self,
        menu: &Node,
        route: Option<&Route<'_>>,
        content: &str,
        changes: &crate::changes::Review,
    ) -> String {
        let title = route.map_or("", |route| route.node.title());
        let path = route.map_or("", |route| route.path.as_str());
        let mut out = self.head(title, self.requested_path, "");
        // Same public release data as the Bootstrap footer. A read-only
        // account need not have the separate status-overview RPC grant.
        let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let value = |name: &str| {
            os.lines()
                .filter_map(|line| line.split_once('='))
                .filter(|(key, _)| *key == name)
                .map(|(_, v)| v.trim_matches([' ', '\'', '"']))
                .next_back()
                .unwrap_or("?")
        };
        let branch = BRANCH;
        let revision = VERSION;
        let name = escape(value("NAME"));
        let release = escape(value("VERSION"));
        let build = escape(value("BUILD_ID"));
        let url = match value("HOME_URL") {
            url if url.starts_with("https://") || url.starts_with("http://") => escape(url),
            _ => "#".to_owned(),
        };
        let _ = write!(
            out,
            r#"<header><a class="brand" href="/">{}</a><ul class="nav" id="topmenu">"#,
            escape(self.host)
        );
        if let Some(admin) = menu.children.iter().find(|c| c.name == "admin") {
            let mut list = admin
                .children
                .iter()
                .filter(|n| n.visible() && !n.title().is_empty())
                .collect::<Vec<_>>();
            list.sort_by_key(|n| n.order());
            for n in list {
                let mut subs = n
                    .children
                    .iter()
                    .filter(|n| n.visible() && !n.title().is_empty())
                    .collect::<Vec<_>>();
                let name = escape(&n.name);
                if subs.is_empty() {
                    if n.action("type") != Some("firstchild") {
                        let _ = write!(
                            out,
                            r#"<li><a href="{ROOT}/admin/{name}">{}</a></li>"#,
                            self.t(n.title())
                        );
                    }
                    continue;
                }
                subs.sort_by_key(|s| s.order());
                let _ = write!(
                    out,
                    r##"<li class="dropdown"><a class="menu" href="#">{}</a><ul class="dropdown-menu">"##,
                    self.t(n.title())
                );
                for sub in subs {
                    let _ = write!(
                        out,
                        r#"<li><a href="{ROOT}/admin/{name}/{}">{}</a></li>"#,
                        escape(&sub.name),
                        self.t(sub.title())
                    );
                }
                out.push_str("</ul></li>");
            }
        }
        out.push_str(r#"</ul><div id="indicators" class="pull-right">"#);
        let deferred = matches!(
            path,
            crate::reboot::PATH | crate::flash::PATH | crate::system::attended::PATH
        );
        if deferred
            || matches!(
                path,
                "admin/status/overview"
                    | crate::firewall::legacy::STANDALONE
                    | crate::firewall::legacy::COMPANION
                    | crate::channel::PATH
                    | crate::system::PATH
                    | crate::system::switch::PATH
                    | crate::system::interfaces::PATH
                    | crate::system::wireless::PATH
                    | crate::system::dhcp::PATH
                    | crate::graph::LOAD
                    | crate::graph::BANDWIDTH
                    | crate::graph::WIRELESS
                    | crate::graph::CONNECTIONS
            )
            || crate::logs::Log::route(path).is_some()
        {
            if deferred {
                out.push_str(r#"<template id="reconnect-status">"#);
            }
            let _ = write!(
                out,
                r#"<span id="refresh" data-indicator="poll-status" data-clickable="true" data-style="active" data-on="{}" data-off="{}">{}</span>"#,
                self.t("Refreshing"),
                self.t("Paused"),
                self.t("Refreshing")
            );
            if deferred {
                out.push_str("</template>");
            }
        }
        out.push_str(&changes.indicator);
        out.push_str(r#"</div></header><div id="maincontent" class="container">"#);
        if route.is_some() && root_password_unset() {
            self.warning(&mut out,"No password set!","There is no password set on this router. Please configure a root password to protect the web interface.","admin/system/admin","Go to password configuration...");
        }
        if route.is_some() && self.recovery {
            self.warning(&mut out,"System running in recovery (initramfs) mode.","No changes to settings will be stored and are lost after rebooting. This mode should only be used to install a firmware upgrade","admin/system/flash","Go to firmware upgrade...");
        }
        if route.is_none() {
            let _ = write!(
                out,
                r#"<noscript><div class="alert-message warning"><h4>{}</h4><p>{}</p></div></noscript>"#,
                self.t("JavaScript required!"),
                self.t(
                    "You must enable JavaScript in your browser or LuCI will not work properly."
                )
            );
        }
        let tabs = route.map_or_else(
            || r#"<div id="tabmenu" style="display:none"></div>"#.to_owned(),
            |route| self.tabs(menu, route),
        );
        let _ = write!(
            out,
            r#"{tabs}{content}</div>
<footer><span>Powered by <a href="https://github.com/openwrt/luci" target="_blank" rel="noreferrer">{branch} ({revision})</a> / <a href="{url}" target="_blank" rel="noreferrer">{name} {release} ({build})</a></span><ul class="breadcrumb pull-right" id="modemenu" style="display:none"></ul></footer>{}</body></html>"#,
            changes.dialog
        );
        out
    }
}

fn root_password_unset() -> bool {
    // Do not load password hashes. This profile places root first.
    let mut prefix = [0u8; 6];
    std::fs::File::open("/etc/shadow")
        .and_then(|mut f| f.read_exact(&mut prefix))
        .is_ok()
        && &prefix == b"root::"
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escape_element_text_as_well_as_attributes() {
        assert_eq!(escape("<>&\"'中"), "&lt;&gt;&amp;&quot;&#39;中");
    }
}
