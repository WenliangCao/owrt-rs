//! Render one inert dialog template, not one device list per LED. Values
//! come from the same projection used to detect stale submissions.
use super::super::render::{actions, description, dropdown_end, messages};
use super::{COLUMNS, Grid, Lights, MODES, Page, Trigger, text};
use crate::{
    overview::{Network, natural},
    page::escape,
};
use std::fmt::Write as _;

const TITLE: &str = r#"<abbr title="Light Emitting Diode">LED</abbr> Configuration"#;
const DESCR: &str = r#"Customizes the behaviour of the device <abbr title="Light Emitting Diode">LED</abbr>s if possible."#;
const LED: &str = r#"<abbr title="Light Emitting Diode">LED</abbr> Name"#;

impl Trigger {
    fn label(self) -> &'static str {
        match self {
            Self::Timer => "Custom flash interval (kernel: timer)",
            Self::Off => "Always off (kernel: none)",
            Self::Network => "Network device activity (kernel: netdev)",
            Self::Heartbeat => "Heartbeat interval (kernel: heartbeat)",
            Self::On => "Always on (kernel: default-on)",
        }
    }
    fn hint(self, page: &Page) -> String {
        match self {
            Self::Timer => page.t("The LED blinks with the configured on/off frequency"),
            Self::Off => page.t("The LED is always in default state off."),
            Self::Network => {
                page.t("The LED flashes with link status and activity on the configured interface.")
            }
            Self::Heartbeat => {
                page.t("The LED flashes to simulate actual heart beat.")
                    + &page.t("The frequency is in direct proportion to 1-minute average CPU load.")
            }
            Self::On => page.t("The LED is always in default state on."),
        }
    }
}

fn label(key: &str) -> &'static str {
    match key {
        "name" => "Name",
        "sysfs" => LED,
        "trigger" => "Trigger",
        "interval" => "Interval",
        "delayon" => "On-State Delay",
        "delayoff" => "Off-State Delay",
        "default" => "Default state",
        "dev" => "Device",
        "mode" => "Trigger Mode",
        "inverted" => "Invert blinking",
        _ => unreachable!(),
    }
}

struct Render<'a> {
    page: &'a Page<'a>,
    lights: &'a Lights,
    links: Option<&'a Network>,
    initial_hint: Option<Trigger>,
    disabled: &'static str,
}

impl Render<'_> {
    fn devices(&self, out: &mut String) {
        let page = self.page;
        let _ = write!(
            out,
            r#"<div class="cbi-dropdown" optional{} tabindex="0" data-absent="{}" data-custom="{}"><ul tabindex="-1"><li placeholder data-value=""><em>{}</em></li>"#,
            self.disabled,
            page.t("Absent Interface"),
            page.t("Custom Interface"),
            page.t("unspecified")
        );
        if let Some(links) = self.links {
            let mut devices = links.physical_names().collect::<Vec<_>>();
            devices.sort_unstable_by(|a, b| natural(a, b));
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
            self.disabled
        );
        dropdown_end(out, "");
    }

    fn field(&self, out: &mut String, key: &str, when: Option<Trigger>) {
        let page = self.page;
        let disabled = self.disabled;
        let when = when.map(Trigger::name).unwrap_or_default();
        let title = description(page.lang.tr(label(key)));
        let name = if key == "dev" { "_net_dev" } else { key };
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="{name}" data-key="{key}" data-when="{when}"><label class="cbi-value-title">{title}</label><div class="cbi-value-field">"#
        );
        match key {
            "sysfs" | "trigger" => {
                let _ = write!(out, r#"<div><select class="cbi-input-select"{disabled}>"#);
                if key == "sysfs" {
                    for name in &self.lights.names {
                        let name = escape(name);
                        let _ = write!(out, r#"<option value="{name}">{name}</option>"#);
                    }
                } else {
                    for t in &self.lights.triggers {
                        let _ = write!(
                            out,
                            r#"<option value="{}" data-hint="{}">{}</option>"#,
                            t.name(),
                            t.hint(page),
                            page.t(t.label())
                        );
                    }
                }
                out.push_str("</select></div>");
            }
            "default" | "inverted" => {
                let _ = write!(
                    out,
                    r#"<div class="cbi-checkbox"><input type="checkbox" value="1"{disabled}><label></label></div>"#
                );
            }
            "dev" => self.devices(out),
            "mode" => {
                let _ = write!(
                    out,
                    r#"<div class="cbi-dropdown" multiple optional tabindex="0"{disabled}><ul tabindex="-1">"#
                );
                for (id, label) in MODES {
                    let _ = write!(
                        out,
                        r#"<li data-value="{id}"><form><input type="checkbox" tabindex="-1"{disabled}></form><label>{}</label></li>"#,
                        page.t(label)
                    );
                }
                dropdown_end(out, "");
            }
            _ => {
                let placeholder = if key == "interval" {
                    r#" placeholder="50""#
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    r#"<div><input type="text" class="cbi-input-text"{placeholder}{disabled}></div>"#
                );
            }
        }
        let hint = match key {
            "interval" => "milliseconds",
            "trigger" => {
                if let Some(t) = self.initial_hint {
                    let _ = write!(
                        out,
                        r#"<div class="cbi-value-description">{}</div>"#,
                        t.hint(page)
                    );
                }
                ""
            }
            "delayon" => "How long (in milliseconds) the LED should be on",
            "delayoff" => "How long (in milliseconds) the LED should be off",
            "inverted" => {
                "When inverted, the LED is continuously lit and flickers instead of it being off by default and blinking on system activity."
            }
            _ => "",
        };
        if !hint.is_empty() {
            let _ = write!(
                out,
                r#"<div class="cbi-value-description">{}</div>"#,
                page.t(hint)
            );
        }
        out.push_str("</div></div>");
    }

    fn dialog(&self, out: &mut String, title: &str) {
        let _ = write!(
            out,
            r#"<template id="led-edit"><h4>{title}</h4><div class="cbi-map"><div class="cbi-section"><div class="cbi-section-node">"#
        );
        for key in COLUMNS {
            self.field(out, key, None);
        }
        for &trigger in &self.lights.triggers {
            for key in trigger.inputs() {
                self.field(out, key, Some(trigger));
            }
        }
        let _ = write!(
            out,
            r#"</div></div></div><div class="button-row"><button class="btn cbi-button">{}</button> <button class="btn cbi-button cbi-button-positive important"{}>{}</button></div></template>"#,
            self.page.t("Dismiss"),
            self.disabled,
            self.page.t("Save")
        );
    }

    fn table(&self, out: &mut String, grid: &Grid) {
        let page = self.page;
        out.push_str(r#"<div id="cbi-system-led" class="cbi-section cbi-tblsection"><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles anonymous">"#);
        let titles = COLUMNS.map(|key| description(page.lang.tr(label(key))));
        for (key, title) in COLUMNS.into_iter().zip(&titles) {
            let _ = write!(
                out,
                r#"<th class="th cbi-section-table-cell" data-sortable-row data-name="{key}">{title}</th>"#
            );
        }
        out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr></thead><tbody class="tbody cbi-section-tbody">"#);
        let titles = titles.map(|t| {
            if let Some((_, tail)) = t.split_once('>') {
                tail.replace("</abbr>", "")
            } else {
                t
            }
        });
        if grid.leds().next().is_none() {
            let _ = write!(
                out,
                r#"<tr class="tr cbi-section-table-row placeholder"><td class="td"><em>{}</em></td></tr>"#,
                page.t("This section contains no values yet")
            );
        }
        for (id, row) in grid.leds() {
            let _ = write!(
                out,
                r#"<tr id="cbi-system-{id}" class="tr cbi-section-table-row" data-sid="{id}" data-section-id="{id}">"#
            );
            for (key, title) in COLUMNS.into_iter().zip(&titles) {
                let _ = write!(
                    out,
                    r#"<td class="td cbi-value-field" data-title="{title}" data-name="{key}" data-widget="CBI.DummyValue">"#
                );
                if let Some(v) = text(row, key).filter(|v| !v.is_empty()) {
                    out.push_str(&escape(v));
                } else {
                    let _ = write!(out, "<em>{}</em>", page.t("none"));
                }
                out.push_str("</td>");
            }
            let edit = page.t("Edit");
            let delete = page.t("Delete");
            let _ = write!(
                out,
                r#"<td class="td cbi-section-table-cell nowrap cbi-section-actions"><div><button title="{}" class="cbi-button drag-handle center" style="cursor:move;user-select:none;-webkit-user-select:none;display:inline-block" draggable="true">☰</button><button title="{edit}" class="btn cbi-button cbi-button-edit">{edit}</button><button title="{delete}" class="btn cbi-button cbi-button-remove"{}>{delete}</button></div></td></tr>"#,
                page.t("Drag to reorder"),
                self.disabled
            );
        }
        let add = page.t("Add LED action");
        let disabled = if self.lights.names.is_empty() || self.lights.triggers.is_empty() {
            " disabled"
        } else {
            self.disabled
        };
        let _ = write!(
            out,
            r#"</tbody></table><div class="cbi-section-create cbi-tblsection-create"><button class="cbi-button cbi-button-add" title="{add}"{disabled}>{add}</button></div></div>"#
        );
    }
}

pub(super) fn view(
    page: &Page,
    grid: &Grid,
    lights: &Lights,
    links: Option<&Network>,
    token: &str,
    write: bool,
) -> String {
    let disabled = if write { "" } else { " disabled" };
    // LuCI initializes Add with the final recognized row's help text,
    // independently of the first option. An empty grid has no help node.
    let initial_hint = grid
        .leds()
        .filter_map(|(_, row)| {
            let name = text(row, "trigger")?;
            Trigger::STOCK.into_iter().find(|t| t.name() == name)
        })
        .last();
    let render = Render {
        initial_hint,
        page,
        lights,
        links,
        disabled,
    };
    let title = description(page.lang.tr(TITLE));
    let mut out = format!(
        r#"<div id="view" data-leds data-token="{}" data-before="{}" data-messages="{}"><div id="cbi-system" class="cbi-map"><h2 name="content">{title}</h2><div class="cbi-map-descr">{}</div>"#,
        escape(token),
        escape(&grid.baseline().to_compact()),
        messages(page),
        description(page.lang.tr(DESCR))
    );
    render.table(&mut out, grid);
    out.push_str("</div>");
    actions(page, disabled, &mut out);
    render.dialog(&mut out, &title);
    out.push_str("</div>");
    out
}
