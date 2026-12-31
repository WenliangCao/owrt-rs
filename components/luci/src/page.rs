//! Server-side native configuration pages. Installed controls, translated strings,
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

/// Runs before the first paint. The WASM module loads too late: the page would
/// show light colours first and then fade the buttons to dark.
const THEME_SCRIPT: &str = r#"(()=>{const r=document.documentElement,m=r.dataset.themeDefault;let v;try{v=localStorage.getItem("luci.mode."+m)}catch{}if(v==="true"||v==="false"){r.dataset.darkmode=v;r.dataset.localMode=""}else if(m==="auto")r.dataset.darkmode=matchMedia("(prefers-color-scheme: dark)").matches})()"#;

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
    fn head(&self, title: &str, path: &str, class: &str, route: &str) -> String {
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
        let extra = if route == "admin/status/overview" {
            format!(r#"<link rel="stylesheet" href="/luci-static/rs/chassis.css?v={asset}">"#)
        } else if crate::graph::is_graph(route) {
            format!(r#"<link rel="stylesheet" href="/luci-static/rs/graph.css?v={asset}">"#)
        } else if matches!(route, crate::system::wireless::PATH | crate::channel::PATH) {
            format!(r#"<link rel="stylesheet" href="/luci-static/rs/radio.css?v={asset}">"#)
        } else if matches!(route, "admin/status/processes" | crate::diagnostics::PATH) {
            format!(r#"<link rel="stylesheet" href="/luci-static/rs/operations.css?v={asset}">"#)
        } else if route == crate::system::interfaces::PATH {
            format!(r#"<link rel="stylesheet" href="/luci-static/rs/interfaces.css?v={asset}">"#)
        } else if matches!(route, crate::system::dhcp::PATH | crate::system::dns::PATH) {
            format!(r#"<link rel="stylesheet" href="/luci-static/rs/instances.css?v={asset}">"#)
        } else if matches!(
            route,
            "admin/system/crontab" | "admin/status/routes" | "admin/status/routesj"
        ) {
            format!(r#"<link rel="stylesheet" href="/luci-static/rs/settings.css?v={asset}">"#)
        } else if crate::logs::Log::route(route).is_some() {
            format!(r#"<link rel="stylesheet" href="/luci-static/rs/logs.css?v={asset}">"#)
        } else {
            String::new()
        };
        format!(
            r#"<!DOCTYPE html>
<html lang="{lang}"{dark}>
<head>
<meta charset="utf-8">
<title>{title}</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="darkreader-lock">
<script>{THEME_SCRIPT}</script>
<link rel="stylesheet" href="{media}/cascade.css?v={VERSION}">
<link rel="stylesheet" media="(prefers-color-scheme: dark)" href="/luci-static/rs/auto.css?v={asset}">
<link rel="stylesheet" href="/luci-static/rs/console.css?v={asset}">{extra}
<link rel="icon" href="{media}/logo_48.png" sizes="48x48">
<link rel="icon" href="{media}/logo.svg" sizes="any">
<script type="module">import boot from '/luci-static/rs/luci.js?v={asset}'; await boot({{module_or_path: '/luci-static/rs/luci_bg.wasm?v={asset}'}});</script>
</head>
<body class="lang_{lang} {class}" data-page="{path}">"#
        )
    }

    pub fn login(&self, title: &str, invalid: bool) -> String {
        let mut html = self.head(title, "", "modal-overlay-active auth", "");
        html.push_str(&self.theme_button());
        let _ = write!(
            html,
            r#"<section hidden></section><div id="view"></div>
<div id="modal_overlay" tabindex="-1"><div class="modal login" role="dialog" aria-modal="true">
<h4><b class="mark">R</b> {} <small>{}</small></h4>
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
            escape(self.host),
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

    fn polling_control(&self) -> String {
        let pause = self.t("Pause live updates");
        let resume = self.t("Resume live updates");
        format!(
            r#"<button type="button" id="refresh" aria-label="{pause}" title="{pause}" data-indicator="poll-status" data-clickable="true" data-style="active" data-on="{pause}" data-off="{resume}">{pause}</button>"#
        )
    }

    fn polling_notice(&self) -> String {
        let paused = self.t("Live updates paused. Showing the last snapshot.");
        let resume = self.t("Resume");
        format!(
            r#"<div id="pause-notice" hidden><span role="status">{paused}</span><button type="button">{resume}</button></div>"#
        )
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
        let mut out = self.head(title, self.requested_path, "", path);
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
        let system = format!("{} {}", value("NAME"), value("VERSION"));
        let secondary = self.navigation(menu, path, &system, &mut out);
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
            )
            || crate::graph::is_graph(path)
            || crate::logs::Log::route(path).is_some()
        {
            if deferred {
                out.push_str(r#"<template id="reconnect-status">"#);
            }
            out.push_str(&self.polling_control());
            if deferred {
                out.push_str("</template>");
            }
        }
        out.push_str(&changes.indicator);
        let _ = write!(out, r#"</div></div>{secondary}"#);
        if path == "admin/status/overview"
            || crate::graph::is_graph(path)
            || crate::logs::Log::route(path).is_some()
        {
            out.push_str(&self.polling_notice());
        }
        out.push_str(r#"<main id="maincontent" tabindex="-1">"#);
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
            r#"{tabs}{content}</main>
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
    fn polling_control_names_pause_and_resume_actions() {
        for (language, pause, resume) in [
            ("en", "Pause live updates", "Resume live updates"),
            ("zh-cn", "暂停实时刷新", "恢复实时刷新"),
        ] {
            let catalog = Catalog::read(language.to_owned());
            let page = Page {
                requested_path: "admin/status/overview",
                lang: &catalog,
                theme: Theme::Auto,
                host: "Atlas",
                recovery: false,
            };
            let control = page.polling_control();
            assert!(control.starts_with("<button "));
            assert!(control.contains(r#"id="refresh""#));
            assert!(control.contains(r#"type="button""#));
            assert!(control.contains(&format!(r#"aria-label="{pause}""#)));
            assert!(control.contains(&format!(r#"title="{pause}""#)));
            assert!(control.contains(&format!(r#"data-on="{pause}" data-off="{resume}""#)));
            let notice = page.polling_notice();
            assert!(notice.contains(r#"id="pause-notice" hidden"#));
            assert!(notice.contains(r#"<span role="status">"#));
        }
    }

    #[test]
    fn the_colour_mode_is_settled_before_any_stylesheet_can_paint() {
        let catalog = Catalog::read("en".to_owned());
        for (theme, root) in [
            (Theme::Auto, r#"<html lang="en" data-theme-default="auto">"#),
            (
                Theme::Dark,
                r#"<html lang="en" data-theme-default="true" data-darkmode="true">"#,
            ),
            (
                Theme::Light,
                r#"<html lang="en" data-theme-default="false" data-darkmode="false">"#,
            ),
        ] {
            let page = Page {
                requested_path: "admin/status/overview",
                lang: &catalog,
                theme,
                host: "Atlas",
                recovery: false,
            };
            let head = page.head("", "", "", "");
            assert!(head.contains(root));
            let script = head.find(THEME_SCRIPT).unwrap();
            assert!(script < head.find("rel=\"stylesheet\"").unwrap());
        }
    }

    #[test]
    fn escape_element_text_as_well_as_attributes() {
        assert_eq!(escape("<>&\"'中"), "&lt;&gt;&amp;&quot;&#39;中");
    }
}
