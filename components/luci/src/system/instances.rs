//! A closed option set shared by rendering and UCI staging. Flags
//! distinguish omitted-on-default from explicit zero; dropdown lists
//! and free-form lists have different storage and validation rules.
use super::{
    Bindings, Json, Page, Status,
    check::{dhcp, dns},
    flag, members,
    patch::Delta,
    render::{badge, dynlist_with_hint},
    string, text, values,
};
use crate::{overview::natural, page::escape};
use std::fmt::Write as _;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Control {
    Input(&'static str),
    List(&'static str),
    Networks,
    Addresses,
    Types,
    Mac,
    Facility,
    Levels,
    On,
    Off,
    Keep,
}

pub(super) struct Field {
    pub name: &'static str,
    pub title: &'static str,
    pub control: Control,
}

pub(super) const fn field(name: &'static str, title: &'static str, control: Control) -> Field {
    Field {
        name,
        title,
        control,
    }
}

impl Field {
    pub fn active(&self, row: &Json) -> bool {
        let get = |key| row.get(key).and_then(Json::as_str).unwrap_or_default();
        match self.name {
            "minport" | "maxport" => get("queryport").is_empty(),
            "rebind_localhost" | "rebind_domain" => get("rebind_protection") == "1",
            "resolvfile" => get("noresolv") != "1",
            "quietdhcp" => get("logdhcp") != "1",
            "tftp_root" | "dhcp_boot" => get("enable_tftp") == "1",
            _ => true,
        }
    }
}

pub(super) struct Tab {
    pub name: &'static str,
    pub title: &'static str,
    pub fields: &'static [Field],
}
const TYPES: [&str; 27] = [
    "ANY",
    "A",
    "AAAA",
    "ALIAS",
    "CAA",
    "CERT",
    "CNAME",
    "DS",
    "HINFO",
    "HIP",
    "HTTPS",
    "KEY",
    "LOC",
    "MX",
    "NAPTR",
    "NS",
    "OPENPGPKEY",
    "PTR",
    "RP",
    "SIG",
    "SOA",
    "SRV",
    "SSHFP",
    "SVCB",
    "TLSA",
    "TXT",
    "URI",
];

pub(super) fn value<'a>(form: &'a Json, key: &str) -> Result<&'a str, Status> {
    text(form, key)
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(Status::Bad)
}

pub(super) fn checked(section: &str, key: &str, s: &str, required: bool) -> Result<(), Status> {
    if (required && s.is_empty())
        || dns::invalid(section, key, s).is_some()
        || dhcp::invalid(section, key, s).is_some()
        || s.chars().any(char::is_control)
    {
        return Err(Status::Bad);
    }
    Ok(())
}

pub(super) fn list(
    section: &str,
    key: &str,
    form: &Json,
    required: bool,
) -> Result<Option<Json>, Status> {
    let Json::Array(items) = form.get(key).ok_or(Status::Bad)? else {
        return Err(Status::Bad);
    };
    if items.is_empty() {
        return if required { Err(Status::Bad) } else { Ok(None) };
    }
    for v in items {
        checked(section, key, v.as_str().ok_or(Status::Bad)?, true)?;
    }
    Ok(Some(Json::Array(items.clone())))
}

pub(super) fn shape(form: &Json, n: usize) -> Result<(), Status> {
    if !matches!(form, Json::Object(_)) || members(form).len() != n {
        return Err(Status::Bad);
    }
    Ok(())
}

pub(super) fn server<'a>(
    section: &str,
    old: &Json,
    form: &Json,
    tabs: impl Iterator<Item = &'a Tab>,
) -> Result<Delta, Status> {
    let mut delta = Delta::default();
    let mut count = 0;
    for tab in tabs {
        for field in tab.fields {
            let key = field.name;
            let val = if field.active(form) {
                count += 1;
                match field.control {
                    Control::Off | Control::Keep | Control::On => {
                        let raw = value(form, key)?;
                        if !matches!(raw, "0" | "1") {
                            return Err(Status::Bad);
                        }
                        let keep = match field.control {
                            Control::On => raw != "1",
                            Control::Off => raw != "0",
                            _ => true,
                        };
                        keep.then(|| string(raw))
                    }
                    Control::List(_) | Control::Networks | Control::Addresses | Control::Types => {
                        let entries = list(section, key, form, false)?;
                        if entries.is_some()
                            && matches!(old.get(key), Some(Json::Str(_)))
                            && values(old, key) == values(form, key)
                        {
                            // Multi-select widgets also accept existing scalar bindings.
                            // Preserve the non-edited representation.
                            old.get(key).cloned()
                        } else {
                            entries
                        }
                    }
                    _ => {
                        let s = value(form, key)?;
                        checked(section, key, s, false)?;
                        (!s.is_empty()).then(|| string(s))
                    }
                }
            } else {
                None
            };
            delta.change(key, old.get(key), val);
        }
    }
    shape(form, count)?;
    Ok(delta)
}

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

impl Bindings {
    pub(super) fn addresses(&self) -> Vec<(&str, &str)> {
        let mut entries = Vec::new();
        for name in self.links.physical_names() {
            let device = self.links.device(name);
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

        entries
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
            Json::Array(values(row, f.name).into_iter().map(string).collect())
        } else {
            string(text(row, f.name).unwrap_or_default())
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
                // widgets.IPSelect renderIfaceBadge: address, then the
                // device name with its type icon.
                for (address, device) in self.networks.addresses() {
                    let (icon, title) = self.networks.links.badge(p, device, true);
                    option(
                        out,
                        address,
                        &format!(
                            r#"<div>{} <span class="ifacebadge">{}<img title="{title}" src="/luci-static/resources/icons/{icon}.svg"></span></div>"#,
                            escape(address),
                            escape(device)
                        ),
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
            Control::Levels => {
                for (i, name) in [
                    "Emergency",
                    "Alert",
                    "Critical",
                    "Error",
                    "Warning",
                    "Notice",
                    "Info",
                    "Debug",
                ]
                .iter()
                .enumerate()
                {
                    option(out, &i.to_string(), &p.t(name), false)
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
        if matches!(
            f.control,
            Control::Mac | Control::Facility | Control::Types | Control::Levels
        ) {
            custom(out, p, multi, disabled);
        }
        out.push_str(r#"</ul><span class="more" tabindex="-1"></span><span class="open" tabindex="-1">▾</span><div><input type="hidden"></div></div>"#);
    }

    pub(super) fn field(
        &self,
        out: &mut String,
        sid: &str,
        row: &Json,
        f: &Field,
        title: String,
        hint: String,
    ) {
        let p = self.page;
        let disabled = self.disabled;
        let key = f.name;
        let id = format!("cbid.dhcp.{sid}.{key}");
        let hidden = if f.active(row) { "" } else { " hidden" };
        let _ = write!(
            out,
            r#"<div class="cbi-value{hidden}" id="cbi-dhcp-{sid}-{key}" data-field="{id}" data-name="{key}" data-widget="CBI.{}" data-option><label class="cbi-value-title" for="widget.{id}">{}</label><div class="cbi-value-field">"#,
            f.control.widget(),
            title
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
        if !hint.is_empty() {
            let _ = write!(out, r#"<div class="cbi-value-description">{hint}</div>"#);
        }
        out.push_str("</div></div>");
    }

    pub(super) fn instance(&self, out: &mut String, id: &str, row: &Json, index: usize) {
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

pub(super) fn add_instance(out: &mut String, p: &Page, disabled: &str) {
    let add = escape(p.lang.context("Add server instance", "Dnsmasq instance"));
    let hint = escape(p.lang.context("New instance name…", "Dnsmasq instance"));
    let _ = write!(
        out,
        r#"<div class="cbi-section-create"><div><input type="text" class="cbi-section-create-name" placeholder="{hint}"{disabled}></div><button class="cbi-button cbi-button-add" data-new-instance title="{add}" disabled>{add}</button></div>"#
    );
}
