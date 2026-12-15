//! The tab structure and controls come from the installed theme. Values
//! stay outside trusted markup, including the previews of binary records.
use super::super::render::{actions, badge, dynlist_with_hint, message_set};
use super::{
    Bindings, Config, Json, Page, Record, TABS,
    fields::{Control, Field, TYPES},
    flag,
    help::{copy, help},
    records, text, values,
};
use crate::{overview::natural, page::escape};
use std::fmt::Write as _;

const MESSAGES: &[&str] = &[
    "valid IP address",
    "valid IPv4 address",
    "valid IPv6 address",
    "value between 0 and 10000",
    "value between 0 and 65535",
    "non-empty value",
    "valid UCI identifier",
    "This section already exists",
    "Invalid input value",
];

pub(super) struct View<'a> {
    pub page: &'a Page<'a>,
    pub disabled: &'static str,
    pub networks: &'a Bindings,
}

pub(super) fn input(out: &mut String, id: &str, placeholder: &str, value: &str, disabled: &str) {
    let _ = write!(
        out,
        r#"<div id="{id}"><input id="widget.{id}" type="text" class="cbi-input-text" placeholder="{}" value="{}"{disabled}></div>"#,
        escape(placeholder),
        escape(value)
    );
}
pub(super) fn custom(out: &mut String, p: &Page, multiple: bool, disabled: &str) {
    let _ = write!(out, r#"<li data-value="-" unselectable>"#);
    if multiple {
        out.push_str(r#"<form><input type="checkbox" tabindex="-1"></form><label>"#);
    }
    let _ = write!(
        out,
        r#"<input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{disabled}>"#,
        p.t("-- custom --")
    );
    if multiple {
        out.push_str("</label>")
    }
    out.push_str("</li>");
}
pub(super) fn option(out: &mut String, id: &str, label: &str, multiple: bool) {
    let _ = write!(out, r#"<li data-value="{}">"#, escape(id));
    if multiple {
        out.push_str(r#"<form><input type="checkbox" tabindex="-1"></form><label>"#)
    }
    out.push_str(label);
    if multiple {
        out.push_str("</label>")
    }
    out.push_str("</li>");
}
impl Control {
    fn widget(self) -> &'static str {
        match self {
            Self::On | Self::Off | Self::Keep => "FlagValue",
            Self::List(_) => "DynamicList",
            Self::Networks => "NetworkSelect",
            Self::Addresses => "IPSelect",
            Self::Types => "MultiValue",
            _ => "Value",
        }
    }
}

impl View<'_> {
    fn dropdown(&self, out: &mut String, id: &str, f: &Field, row: &Json) {
        let p = self.page;
        let disabled = self.disabled;
        let multi = matches!(
            f.control,
            Control::Types | Control::Networks | Control::Addresses
        );
        let opts = match f.control {
            Control::Types => r#" multiple data-plain data-display="5" data-free-text"#,
            Control::Networks | Control::Addresses => " multiple data-free-text",
            _ => "",
        };
        let prompt = if f.control == Control::Types {
            "-- Please choose --"
        } else {
            "unspecified"
        };
        let initial = if multi {
            Json::Array(values(row, f.name).into_iter().map(super::string).collect())
        } else {
            super::string(text(row, f.name).unwrap_or_default())
        };
        let _ = write!(
            out,
            r#"<div id="{id}" class="cbi-dropdown" optional tabindex="0" data-empty="{}" data-choice="{}"{disabled}{opts}><ul tabindex="-1">"#,
            p.t(prompt),
            escape(&initial.to_compact())
        );
        match f.control {
            Control::Types => {
                for name in TYPES {
                    option(out, name, name, true)
                }
            }
            Control::Networks => {
                let mut entries = self
                    .networks
                    .bindings()
                    .filter(|(name, _)| f.name == "notinterface" || *name != "loopback")
                    .collect::<Vec<_>>();
                entries.sort_by(|a, b| natural(a.0, b.0));
                for (name, device) in entries {
                    option(
                        out,
                        name,
                        &badge(p, Some(self.networks), name, device),
                        true,
                    )
                }
            }
            Control::Addresses => {
                let mut entries = Vec::new();
                for name in self.networks.links.physical_names() {
                    let device = self.networks.links.device(name);
                    for key in ["ipaddrs", "ip6addrs"] {
                        for addr in device.get(key).and_then(Json::as_array).unwrap_or_default() {
                            if let Some(host) = text(addr, "address") {
                                entries.push((host, name));
                            }
                        }
                    }
                }
                entries.sort_by(|a, b| natural(a.0, b.0));
                entries.dedup_by_key(|v| v.0);
                for (address, device) in entries {
                    option(
                        out,
                        address,
                        &format!("{} ({})", escape(address), escape(device)),
                        true,
                    );
                }
            }
            Control::Mac => {
                for (value, label) in [
                    ("", "off"),
                    ("1", "enabled (default)"),
                    ("base64", "base64"),
                    ("text", "text"),
                ] {
                    option(out, value, &p.t(label), false)
                }
            }
            Control::Facility => {
                let _ = write!(
                    out,
                    r#"<li placeholder data-value=""><em>{}</em></li>"#,
                    p.t("unspecified")
                );
                for name in [
                    "KERN", "USER", "MAIL", "DAEMON", "AUTH", "LPR", "NEWS", "UUCP", "CRON",
                    "LOCAL0", "LOCAL1", "LOCAL2", "LOCAL3", "LOCAL4", "LOCAL5", "LOCAL6", "LOCAL7",
                ] {
                    option(out, name, name, false)
                }
                option(out, "-", &p.t("stderr"), false);
            }
            _ => {}
        }
        if matches!(f.control, Control::Mac | Control::Facility | Control::Types) {
            custom(out, p, multi, disabled);
        }
        out.push_str(r#"</ul><span class="more" tabindex="-1"></span><span class="open" tabindex="-1">▾</span><div><input type="hidden"></div></div>"#);
    }

    fn field(&self, out: &mut String, sid: &str, row: &Json, f: &Field) {
        let p = self.page;
        let disabled = self.disabled;
        let key = f.name;
        let id = format!("cbid.dhcp.{sid}.{key}");
        let hidden = if f.active(row) { "" } else { " hidden" };
        let _ = write!(
            out,
            r#"<div class="cbi-value{hidden}" id="cbi-dhcp-{sid}-{key}" data-field="{id}" data-name="{key}" data-widget="CBI.{}" data-option><label class="cbi-value-title" for="widget.{id}">{}</label><div class="cbi-value-field">"#,
            f.control.widget(),
            copy(p, f.title)
        );
        let raw = text(row, key);
        match f.control {
            Control::On | Control::Off | Control::Keep => {
                let check = if raw.map_or(f.control == Control::On, |v| v == "1") {
                    " checked"
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    r#"<div id="{id}" class="cbi-checkbox"><input id="widget.{id}" type="checkbox" value="1"{check}{disabled}><label for="widget.{id}"></label></div>"#
                );
            }
            Control::Input(hint) => {
                let placeholder = if key == "queryport" {
                    p.lang.tr(hint)
                } else {
                    hint
                };
                input(out, &id, placeholder, raw.unwrap_or_default(), disabled)
            }
            Control::List(hint) => dynlist_with_hint(out, &id, disabled, row.get(key), hint),
            _ => self.dropdown(out, &id, f, row),
        }
        let hint = help(p, key);
        if !hint.is_empty() {
            let _ = write!(out, r#"<div class="cbi-value-description">{hint}</div>"#);
        }
        out.push_str("</div></div>");
    }

    fn instance(&self, out: &mut String, id: &str, row: &Json, index: usize) {
        let p = self.page;
        let context = |key| p.lang.context(key, "Dnsmasq instance");
        let label = |first, numbered, named| {
            if !flag(row, ".anonymous") {
                escape(context(named)).replace("%q", id)
            } else if index == 0 {
                escape(context(first))
            } else {
                escape(context(numbered)).replace("%d", &(index + 1).to_string())
            }
        };
        let name = label(
            "Default instance",
            "Unnamed instance #%d",
            r#"Instance "%q""#,
        );
        let remove = label(
            "Remove default instance",
            "Remove instance #%d",
            r#"Remove instance "%q""#,
        );
        let _ = write!(
            out,
            r#"<div class="cbi-section-remove right"><button class="cbi-button" data-remove-instance="{id}"{}>{remove}</button></div><h3>{name}</h3>"#,
            self.disabled
        );
    }
}

pub(super) fn tab(out: &mut String, name: &str, title: &str, visible: bool) {
    let hidden = if visible {
        ""
    } else {
        r#" style="display:none""#
    };
    let _ = write!(
        out,
        r##"<li class="cbi-tab-disabled" data-tab="{name}"{hidden}><a href="#">{title}</a></li>"##
    );
}
pub(super) fn container(out: &mut String, sid: &str, key: &str, title: &str) {
    let _ = write!(
        out,
        r#"<div id="container.dhcp.{sid}.{key}" data-tab="{key}" data-tab-title="{title}" data-tab-active="false">"#
    );
}

pub(super) fn view(
    p: &Page,
    c: &Config,
    token: &str,
    write: bool,
    networks: &Bindings,
    sets: Option<&Json>,
    hints: &Json,
) -> String {
    let disabled = if write { "" } else { " disabled" };
    let r = View {
        page: p,
        disabled,
        networks,
    };
    let mut out = format!(
        r#"<div id="view" data-dns data-token="{}" data-before="{}" data-values="{}" data-messages="{}"><div id="cbi-dhcp" class="cbi-map"><h2 name="content">{}</h2><div id="cbi-dhcp-dnsmasq" class="cbi-section">"#,
        escape(token),
        c.revision(),
        escape(&records::projection(c).to_compact()),
        message_set(p, MESSAGES),
        p.t("DNS")
    );
    let multiple = c.instances().count() > 1;
    let label = |title| p.t(title).replace("&amp;amp;", "&amp;");
    for (i, (sid, row)) in c.instances().enumerate() {
        if multiple {
            r.instance(&mut out, sid, row, i)
        }
        let _ = write!(out, r#"<ul class="cbi-tabmenu" data-book="{sid}">"#);
        for t in TABS {
            tab(
                &mut out,
                t.name,
                &label(t.title),
                t.name != "dnssecopt" || c.dnssec,
            )
        }
        let _ = write!(
            out,
            r#"</ul><div id="cbi-dhcp-{sid}" class="cbi-section-node cbi-section-node-tabbed" data-section-id="{sid}" data-instance="{sid}" data-kind="dnsmasq" data-initialized="true">"#
        );
        for t in TABS {
            container(&mut out, sid, t.name, &label(t.title));
            match t.name {
                "dnsrecords" => r.records(&mut out, c, sid),
                "ipsets" => r.grid(&mut out, c, Record::Set),
                "dnssecopt" if !c.dnssec => (),
                _ => {
                    for f in t.fields {
                        r.field(&mut out, sid, row, f)
                    }
                }
            }
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }
    let add = escape(p.lang.context("Add server instance", "Dnsmasq instance"));
    let hint = escape(p.lang.context("New instance name…", "Dnsmasq instance"));
    let _ = write!(
        out,
        r#"<div class="cbi-section-create"><div><input type="text" class="cbi-section-create-name" placeholder="{hint}"{disabled}></div><button class="cbi-button cbi-button-add" data-new-instance title="{add}" disabled>{add}</button></div></div></div>"#
    );
    actions(p, disabled, &mut out);
    for kind in [Record::Host, Record::Raw, Record::Set] {
        r.template(&mut out, kind, sets, hints)
    }
    out.push_str("</div>");
    out
}
