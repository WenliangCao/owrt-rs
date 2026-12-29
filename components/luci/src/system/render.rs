//! Render the installed Bootstrap controls and keep volatile values in
//! text/attribute contexts. The clock and the edit baseline are independent.
use super::{
    schema::{Field, Form, Section, Widget},
    text,
};
use crate::{
    overview,
    page::{Page, escape},
};
use owrt_ubus::json::Json;
use std::fmt::Write as _;

// Translations contain localized abbreviation titles. Only restore
// the inline elements used by these fixed descriptions.
pub(super) fn description(mut input: &str) -> String {
    let mut out = String::new();
    while let Some((plain, rest)) = input.split_once('<') {
        out.push_str(&escape(plain));
        let Some((tag, tail)) = rest.split_once('>') else {
            out.push_str("&lt;");
            input = rest;
            break;
        };
        if matches!(
            tag,
            "/abbr" | "strong" | "/strong" | "em" | "/em" | "code" | "/code" | "br" | "br /"
        ) {
            let _ = write!(out, "<{tag}>");
        } else if let Some(title) = tag
            .strip_prefix("abbr title=\"")
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| {
                tag.strip_prefix("abbr title='")
                    .and_then(|s| s.strip_suffix('\''))
            })
        {
            let _ = write!(out, r#"<abbr title="{}">"#, escape(title));
        } else {
            let _ = write!(out, "&lt;{}&gt;", escape(tag));
        }
        input = tail;
    }
    out.push_str(&escape(input));
    out
}

pub(super) fn dynlist(out: &mut String, id: &str, disabled: &str, value: Option<&Json>) {
    dynlist_with_hint(out, id, disabled, value, "");
}
pub(super) fn dynlist_with_hint(
    out: &mut String,
    id: &str,
    disabled: &str,
    value: Option<&Json>,
    placeholder: &str,
) {
    let hint = if placeholder.is_empty() {
        String::new()
    } else {
        format!(r#" placeholder="{}""#, escape(placeholder))
    };
    let _ = write!(out, r#"<div id="{id}" class="cbi-dynlist"{disabled}>"#);
    if let Some(value) = value {
        let items = value
            .as_array()
            .unwrap_or_else(|| std::slice::from_ref(value));
        for s in items
            .iter()
            .filter_map(Json::as_str)
            .filter(|s| !s.is_empty())
            .map(escape)
        {
            let _ = write!(
                out,
                r#"<div class="item" tabindex="0" draggable="true"><span>{s}</span><input type="hidden" value="{s}"></div>"#
            );
        }
    }
    let _ = write!(
        out,
        r#"<div class="add-item control-group"><input id="widget.{id}" type="text" class="cbi-input-text"{hint}{disabled}><div class="btn cbi-button cbi-button-add">+</div></div></div>"#
    );
}

struct Render<'a> {
    page: &'a Page<'a>,
    form: &'a Form<'a>,
    values: Json,
    disabled: &'static str,
    now: i64,
}

pub(super) fn item(out: &mut String, value: &str, current: &str, html: &str) {
    let state = if value == current {
        r#" selected="" display="0""#
    } else {
        ""
    };
    let _ = write!(
        out,
        r#"<li data-value="{}"{state}>{html}</li>"#,
        escape(value)
    );
}

pub(super) fn dropdown_end(out: &mut String, value: &str) {
    let _ = write!(
        out,
        r#"</ul><span class="more" tabindex="-1">···</span><span class="open" tabindex="-1">▾</span><div><input type="hidden" value="{}"></div></div>"#,
        escape(value)
    );
}

impl Render<'_> {
    fn clock(&self, out: &mut String) {
        let attrs = overview::time_options(Some(self.form.system), "UTC");
        let disabled = self.disabled;
        let _ = write!(
            out,
            r#"<input id="localtime" type="text" readonly data-clock="{}" {attrs}><br><span class="control-group"><button class="cbi-button cbi-button-apply" data-sync="browser"{disabled}>{}</button> "#,
            self.now,
            self.page.t("Sync with browser")
        );
        if self.form.data.daemon == Some(true) {
            let _ = write!(
                out,
                r#"<button class="cbi-button cbi-button-apply" data-sync="ntp"{disabled}>{}</button>"#,
                self.page.t("Sync with NTP-Server")
            );
        }
        out.push_str("</span>")
    }
    fn control(&self, out: &mut String, f: &Field<'_>, id: &str) {
        let disabled = self.disabled;
        let current = text(&self.values, f.name).unwrap_or("");
        let value = escape(current);
        match &f.widget {
            Widget::Clock => self.clock(out),
            Widget::Input(placeholder) => {
                let _ = write!(
                    out,
                    r#"<div id="{id}"><input id="widget.{id}" type="text" class="cbi-input-text" value="{value}" placeholder="{placeholder}"{disabled}></div>"#
                );
            }
            Widget::Notes => {
                let readonly = if disabled.is_empty() { "" } else { " readonly" };
                // A leading newline immediately after <textarea> is stripped by HTML.
                let _ = write!(
                    out,
                    r#"<div id="{id}" style="width:100%"><textarea id="widget.{id}" class="cbi-input-textarea" style="width: 100%;" wrap="off"{readonly}>
{value}</textarea></div>"#
                );
            }
            Widget::Choice(choices) => {
                let _ = write!(
                    out,
                    r#"<div id="{id}"><select id="widget.{id}" class="cbi-input-select"{disabled}>"#
                );
                for (key, label) in choices {
                    let selected = if *key == current { " selected" } else { "" };
                    let display = match f.name {
                        "zonename" | "_mediaurlbase" | "log_proto" | "zram_comp_algo" => {
                            escape(label)
                        }
                        "_lang" if *key != "auto" => escape(label),
                        _ => self.page.t(label),
                    };
                    let _ = write!(
                        out,
                        r#"<option value="{}"{selected}>{display}</option>"#,
                        escape(key)
                    );
                }
                out.push_str("</select></div>");
            }
            Widget::Flag(_) => {
                let checked = if current == "1" { " checked" } else { "" };
                let _ = write!(
                    out,
                    r#"<div id="{id}" class="cbi-checkbox"><input id="widget.{id}" type="checkbox" value="1"{checked}{disabled}><label for="widget.{id}"></label></div>"#
                );
            }
            Widget::Network => network(
                self.page,
                disabled,
                self.form.data.networks.as_ref(),
                out,
                id,
                current,
            ),
            Widget::Servers => dynlist(out, id, disabled, self.values.get("server")),
        }
    }
    fn field(&self, out: &mut String, f: &Field<'_>, index: usize) {
        let package = if f.section == Section::Luci {
            "luci"
        } else {
            "system"
        };
        let section = escape(self.form.id);
        let key = f.name;
        let id = format!("cbid.{package}.{section}.{key}");
        let hidden = if f.active(&self.values) {
            ""
        } else {
            " hidden"
        };
        let _ = write!(
            out,
            r#"<div class="cbi-value{hidden}" id="cbi-{package}-{section}-{key}" data-index="{index}" data-field="{id}" data-name="{key}"><label class="cbi-value-title" for="widget.{id}">{}</label><div class="cbi-value-field">"#,
            self.page.t(f.title)
        );
        self.control(out, f, &id);
        if !f.help.is_empty() {
            let _ = write!(
                out,
                r#"<div class="cbi-value-description">{}</div>"#,
                self.page.t(f.help)
            );
        }
        out.push_str("</div></div>");
    }
}

pub(super) fn badge(
    page: &Page,
    networks: Option<&super::Bindings>,
    name: &str,
    device: &str,
) -> String {
    let label = if let Some(net) = networks.filter(|_| !device.is_empty()) {
        let (icon, title) = net.links.badge(page, device, true);
        format!(r#"<img title="{title}" src="/luci-static/resources/icons/{icon}.svg">"#)
    } else {
        format!(
            r#"<em class="hide-close">{}</em><em class="hide-open">-</em>"#,
            page.t("(no interfaces attached)")
        )
    };

    format!(
        r#"<span class="ifacebadge">{}: {label}</span>"#,
        escape(name)
    )
}
pub(super) fn network(
    page: &Page,
    disabled: &str,
    networks: Option<&super::Bindings>,
    out: &mut String,
    id: &str,
    current: &str,
) {
    let _ = write!(
        out,
        r#"<div id="{id}" class="cbi-dropdown" optional{} tabindex="0"><ul tabindex="-1">"#,
        disabled
    );
    item(
        out,
        "",
        current,
        &format!("<em>{}</em>", page.t("unspecified")),
    );
    let mut interfaces: Vec<_> = networks
        .into_iter()
        .flat_map(|net| net.bindings())
        .collect();
    // Never turn an existing binding into "all" if netifd is unavailable.
    if !current.is_empty() && !interfaces.iter().any(|(name, _)| *name == current) {
        interfaces.push((current, ""));
    }
    interfaces.sort_by(|a, b| overview::natural(a.0, b.0));
    for (name, device) in interfaces {
        item(out, name, current, &badge(page, networks, name, device));
    }
    dropdown_end(out, current);
}
pub(super) fn devices(
    page: &Page,
    links: Option<&overview::Network>,
    disabled: &str,
    out: &mut String,
) {
    device_menu(page, links, disabled, out, false)
}

pub(super) fn device_menu(
    page: &Page,
    links: Option<&overview::Network>,
    disabled: &str,
    out: &mut String,
    required: bool,
) {
    let mode = if required {
        " data-mandatory"
    } else {
        " optional"
    };
    let _ = write!(
        out,
        r#"<div class="cbi-dropdown"{mode}{disabled} tabindex="0" data-absent="{}" data-custom="{}"><ul tabindex="-1">"#,
        page.t("Absent Interface"),
        page.t("Custom Interface")
    );
    if !required {
        let _ = write!(
            out,
            r#"<li placeholder data-value=""><em>{}</em></li>"#,
            page.t("unspecified")
        );
    }
    if let Some(links) = links {
        let mut devices = links.physical_names().collect::<Vec<_>>();
        devices.sort_unstable_by(|a, b| overview::natural(a, b));
        for name in devices {
            let (icon, title) = links.badge(page, name, true);
            let joined = links
                .bindings()
                .filter(|(_, dev)| *dev == name)
                .map(|(iface, _)| escape(iface))
                .collect::<Vec<_>>()
                .join(", ");
            let suffix = if joined.is_empty() {
                String::new()
            } else {
                format!(" ({joined})")
            };
            let name = escape(name);
            let _ = write!(
                out,
                r#"<li data-value="{name}"><img title="{title}" src="/luci-static/resources/icons/{icon}.svg"><span class="hide-open">{name}</span><span class="hide-close">{title}{suffix}</span></li>"#
            );
        }
    }
    let _ = write!(
        out,
        r#"<li data-value="-" unselectable><input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{}></li>"#,
        page.t("-- custom --"),
        disabled
    );
    dropdown_end(out, "");
}

pub(super) fn save_actions(page: &Page, disabled: &str, out: &mut String) {
    let _ = write!(
        out,
        r#"<div class="cbi-page-actions"><div class="cbi-dropdown btn cbi-button cbi-button-apply important"{disabled} tabindex="0"><ul tabindex="-1">"#
    );
    item(out, "0", "0", &page.t("Save & Apply"));
    item(out, "1", "0", &page.t("Apply unchecked"));
    dropdown_end(out, "0");
    let _ = write!(
        out,
        r#" <button class="cbi-button cbi-button-save"{disabled}>{}</button> "#,
        page.t("Save"),
    );
}
pub(super) fn actions(page: &Page, disabled: &str, out: &mut String) {
    save_actions(page, disabled, out);
    let _ = write!(
        out,
        r#"<button class="cbi-button cbi-button-reset"{disabled}>{}</button></div>"#,
        page.t("Reset")
    );
}

/// These grids use Journal::finish_order, including for option deletes.
pub(super) fn ordered_actions(page: &Page, disabled: &str, out: &mut String) {
    if disabled.is_empty() {
        let note = page.label(
            "Save the order separately. Deleting a row or clearing an option in the same save skips reordering.",
            "请单独保存排序。同次保存若删除行或清除配置项，排序会被跳过。",
        );
        let _ = write!(out, r#"<p data-order-note role="status" hidden>{note}</p>"#);
    }
    actions(page, disabled, out);
}

pub(super) fn messages(page: &Page) -> String {
    message_set(page, &[])
}
pub(super) fn message_set(page: &Page, extra: &[&str]) -> String {
    let messages = Json::Object(
        [
            "Save error",
            "An error occurred while saving the form:",
            "Dismiss",
            "Option \"%s\" contains an invalid input value.",
            "Expecting: %s",
            "valid hostname",
            "valid hostname or IP address",
            "valid port value",
            "positive integer value",
            "No changes to apply",
            "Request failed",
        ]
        .into_iter()
        .chain(extra.iter().copied())
        .map(|name| (name.to_owned(), crate::bus::string(page.lang.tr(name))))
        .collect(),
    );
    escape(&messages.to_compact())
}
pub(super) fn view(
    page: &Page<'_>,
    form: &Form<'_>,
    now: i64,
    token: &str,
    writable: bool,
) -> String {
    let r = Render {
        page,
        form,
        values: form.values(),
        disabled: if writable { "" } else { " disabled" },
        now,
    };
    let id = escape(form.id);
    let mut out=format!(r#"<div id="view" data-system data-token="{}" data-before="{}" data-messages="{}"><div id="cbi-system" class="cbi-map"><h2 name="content">{}</h2><div class="cbi-map-descr">{}</div><div id="cbi-system-system" class="cbi-section"><h3>{}</h3><ul class="cbi-tabmenu">"#,escape(token),escape(&r.values.to_compact()),messages(page),page.t("System"),page.t("Here you can configure the basic aspects of your device like its hostname or the timezone."),page.t("System Properties"));
    for tab in &form.tabs {
        let _ = write!(
            out,
            r##"<li data-tab="{}"><a href="#">{}</a></li>"##,
            tab.id,
            page.t(tab.title)
        );
    }
    let _ = write!(
        out,
        r#"</ul><div id="cbi-system-{id}" class="cbi-section-node cbi-section-node-tabbed" data-section-id="{id}" data-initialized="true">"#
    );
    for tab in &form.tabs {
        let _ = write!(
            out,
            r#"<div id="container.system.{id}.{}" data-tab="{}" data-tab-title="{}">"#,
            tab.id,
            tab.id,
            page.t(tab.title)
        );
        for (index, field) in tab.fields.iter().enumerate() {
            r.field(&mut out, field, index);
        }
        out.push_str("</div>");
    }
    out.push_str("</div></div></div>");
    actions(page, r.disabled, &mut out);
    out.push_str("</div>");
    out
}

pub(super) fn row_actions(page: &Page, disabled: &str, out: &mut String) {
    edit_actions(page, disabled, out, false);
}
pub(super) fn edit_actions(page: &Page, disabled: &str, out: &mut String, cloneable: bool) {
    table_actions(page, disabled, out, Some(cloneable));
}

pub(super) fn table_actions(page: &Page, disabled: &str, out: &mut String, editable: Option<bool>) {
    grid_actions(page, disabled, out, editable, true)
}

pub(super) fn grid_actions(
    page: &Page,
    disabled: &str,
    out: &mut String,
    editable: Option<bool>,
    sortable: bool,
) {
    let copy = if editable == Some(true) {
        let title = page.t("Clone");
        format!(
            r#"<button title="{title}" class="btn cbi-button cbi-button-neutral"{disabled}>{title}</button>"#
        )
    } else {
        String::new()
    };
    let edit = if editable.is_some() {
        let label = page.t("Edit");
        format!(
            r#"<button title="{label}" class="btn cbi-button cbi-button-edit">{label}</button>"#
        )
    } else {
        String::new()
    };
    let delete = page.t("Delete");
    out.push_str(r#"<td class="td cbi-section-table-cell nowrap cbi-section-actions"><div>"#);
    if sortable {
        let _ = write!(
            out,
            r#"<button title="{}" class="cbi-button drag-handle center" style="cursor:move;user-select:none;-webkit-user-select:none;display:inline-block" draggable="true">☰</button>"#,
            page.t("Drag to reorder")
        );
    }
    let _ = write!(
        out,
        r#"{edit}{copy}<button title="{delete}" class="btn cbi-button cbi-button-remove"{}>{delete}</button></div></td></tr>"#,
        disabled
    );
}
