//! Only a projected option can reach a UCI write. Labels, visible
//! controls and values share the same description of each field.
use super::super::control::Renderer;
pub(super) use super::super::control::{Control, Field, Options, field, name};
use super::{Call, Json, Live, Packages, Page, Session, escape, flag, string, text};
use std::fmt::Write as _;

pub(super) struct Form<'a> {
    pub cfg: &'a Packages,
    pub live: &'a Live,
    pub page: &'a Page<'a>,
    pub disabled: &'static str,
    pub available: Available,
}

pub(super) struct Available {
    pub features: Json,
    pub tables: Vec<(String, u32)>,
    pub modems: Options,
}

impl Available {
    pub fn read(bus: &mut impl Call, s: &Session, modems: bool) -> Self {
        let features = s
            .invoke(bus, "luci", "getFeatures", [])
            .unwrap_or(Json::Null);
        let tables = super::super::routing::table_names(bus, s);
        let mut names = Options::new();
        if modems {
            for path in ["/dev/", "/dev/tts/"] {
                if !s.has(bus, "file", path, "list") {
                    continue;
                }
                let Ok(reply) = s.invoke(bus, "file", "list", [("path", string(path))]) else {
                    continue;
                };
                let list = reply
                    .get("entries")
                    .and_then(Json::as_array)
                    .unwrap_or_default();
                for name in list.iter().filter_map(|v| text(v, "name")) {
                    if (name.strip_prefix("tty").is_some_and(|tail| {
                        tail.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                    }) || name.starts_with("cdc-wdm")
                        || !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()))
                        && !name.contains('/')
                        && !name.chars().any(char::is_control)
                    {
                        let id = format!("{path}{name}");
                        names.push((id.clone(), escape(&id)));
                    }
                }
            }
            names.sort_unstable();
        }
        Self {
            features,
            tables,
            modems: names,
        }
    }

    pub fn has(&self, key: &str) -> bool {
        flag(&self.features, key) || matches!(self.features.get(key), Some(Json::Object(_)))
    }
}

impl Form<'_> {
    pub fn tr(&self, title: &str) -> String {
        self.renderer().tr(title)
    }
    pub fn options(&self, entries: &[(&str, &str)]) -> Options {
        self.renderer().options(entries)
    }

    pub fn render_field(&self, out: &mut String, sid: &str, row: &Json, f: &Field) {
        self.render_option(out, "network", sid, row, f)
    }
    pub fn render_option(&self, out: &mut String, package: &str, sid: &str, row: &Json, f: &Field) {
        self.renderer().render_option(out, package, sid, row, f)
    }
    pub(super) fn renderer(&self) -> Renderer<'_> {
        Renderer {
            page: self.page,
            disabled: self.disabled,
        }
    }

    pub fn panel(
        &self,
        sid: &str,
        heading: &str,
        kind: &str,
        tabs: &[(&str, &str, String)],
    ) -> String {
        let mut out = format!(
            r#"<div class="modal cbi-modal interface-modal" data-kind="{kind}" data-edit="{sid}" role="dialog" aria-modal="true"><h4>{heading}</h4><div id="cbi-network" class="cbi-map"><div class="cbi-section"><ul class="cbi-tabmenu">"#
        );
        for (i, (tab, title, _)) in tabs.iter().enumerate() {
            let class = if i == 0 {
                "cbi-tab"
            } else {
                "cbi-tab-disabled"
            };
            let _ = write!(
                out,
                r##"<li class="{class}" data-tab="{tab}"><a href="#" aria-current="{}">{}</a></li>"##,
                i == 0,
                self.page.t(title)
            );
        }
        let _ = write!(
            out,
            r#"</ul><div id="cbi-network-{sid}" class="cbi-section-node cbi-section-node-tabbed" data-section-id="{sid}" data-initialized="true">"#
        );
        for (i, (tab, title, body)) in tabs.iter().enumerate() {
            let active = if i == 0 {
                r#" data-tab-active="true""#
            } else {
                ""
            };
            let _ = write!(
                out,
                r#"<div id="container.network.{sid}.{tab}" data-tab="{tab}" data-tab-title="{}"{active}>{body}</div>"#,
                self.page.t(title)
            );
        }
        let _ = write!(
            out,
            r#"</div></div></div><div class="button-row"><button class="btn cbi-button" data-op="dismiss">{}</button> <button class="btn cbi-button cbi-button-positive important" data-op="save"{}>{}</button></div></div>"#,
            self.page.t("Dismiss"),
            self.disabled,
            self.page.t("Save")
        );
        out
    }
}
