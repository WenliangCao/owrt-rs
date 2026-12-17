//! Server-generated LuCI controls; link refreshes never carry editor state.
use super::super::render::{actions, description, message_set};
use super::{
    Call, Fabric, Json, Page, Session, Snapshot, Status,
    edit::{Migration, Mode},
    flag, number, query, text,
};
use crate::{bus::string, page::escape};
use std::fmt::Write as _;

const INTRO: &str = "The network ports on this device can be combined to several <abbr title='Virtual Local Area Network'>VLAN</abbr>s in which computers can communicate directly with each other. <abbr title='Virtual Local Area Network'>VLAN</abbr>s are often used to separate different network segments. Often there is by default one Uplink port for a connection to the next greater network like the internet and other ports for a local network.";
const UNKNOWN: &str =
    "Switch %q has an unknown topology - the VLAN settings might not be accurate.";
const RENAME: &str = "Interface %q device auto-migrated from %q to %q.";

pub(super) fn notice(p: &Page, m: Migration<'_>) -> String {
    let mut fields = [m.interface, &m.from, &m.to].into_iter();
    let mut parts = p.lang.tr(RENAME).split("%q");
    let mut out = parts.next().unwrap_or("").to_owned();
    for piece in parts {
        let _ = write!(out, "\"{}\"{piece}", fields.next().unwrap_or(""));
    }
    out
}

fn status(p: &Page, entry: &Json) -> (String, String) {
    let (state, label) = if flag(entry, "link") {
        let speed = entry
            .get("speed")
            .and_then(|v| match v {
                Json::Int(n) => Some(*n),
                _ => None,
            })
            .unwrap_or(0);
        let mode = if flag(entry, "duplex") {
            "full-duplex"
        } else {
            "half-duplex"
        };
        (
            "up",
            format!("{speed}{}\n{}", p.lang.tr("baseT"), p.lang.tr(mode)),
        )
    } else {
        ("down", p.lang.tr("no link").to_owned())
    };
    let label = escape(&label);
    (
        format!(
            r#"<img src="/luci-static/resources/icons/port_{state}.svg"><br>{}"#,
            label.replace('\n', "<br>")
        ),
        label,
    )
}

fn states(response: &Json) -> &[Json] {
    response
        .get("result")
        .and_then(Json::as_array)
        .unwrap_or_default()
}

pub(super) fn links(p: &Page, response: &Json) -> Json {
    Json::Object(
        states(response)
            .iter()
            .filter_map(|entry| {
                let id = number(entry.get("port"))?;
                Some((id.to_string(), string(status(p, entry).0)))
            })
            .collect(),
    )
}

struct Table<'a> {
    fabric: &'a Fabric<'a>,
    page: &'a Page<'a>,
    disabled: &'static str,
}

impl Table<'_> {
    fn heading(&self, label: &str) -> String {
        let f = self.fabric;
        let mut title = self
            .page
            .lang
            .tr(label)
            .replacen("%q", &format!("\"{}\"", f.name), 1);
        if let Some(extra) = &f.features.title {
            let _ = write!(title, " ({extra})");
        }
        escape(&title)
    }

    fn settings(&self, out: &mut String) {
        let f = self.fabric;
        let sid = f.sid;
        let disabled = self.disabled;
        let _ = write!(
            out,
            r#"<div class="cbi-section"><h3>{}</h3><div id="cbi-network-{sid}" class="cbi-section-node" data-section-id="{sid}" data-switch-options>"#,
            self.heading("Switch %q")
        );
        let mut count = 0;
        let mut mirror = false;
        for (key, label, on, default) in f.features.flags() {
            let enabled = text(f.options, key).map_or(default == Some(true), |v| v == on);
            let checked = if enabled { " checked" } else { "" };
            mirror |= enabled && matches!(key, "enable_mirror_tx" | "enable_mirror_rx");
            let id = format!("cbid.network.{sid}.{key}");
            let _ = write!(
                out,
                r#"<div class="cbi-value" id="cbi-network-{sid}-{key}" data-index="{count}" data-field="{id}" data-name="{key}" data-widget="CBI.FlagValue"><label class="cbi-value-title" for="widget.{id}">{}</label><div class="cbi-value-field"><div id="{id}" class="cbi-checkbox"><input type="checkbox" id="widget.{id}" value="{on}"{checked}{disabled}><label for="widget.{id}"></label></div></div></div>"#,
                self.page.t(label)
            );
            count += 1;
        }
        if f.features.mirror {
            let hidden = if mirror { "" } else { " hidden" };
            for (key, label) in [
                ("mirror_source_port", "Mirror source port"),
                ("mirror_monitor_port", "Mirror monitor port"),
            ] {
                let id = format!("cbid.network.{sid}.{key}");
                let _ = write!(
                    out,
                    r#"<div class="cbi-value{hidden}" id="cbi-network-{sid}-{key}" data-mirror data-index="{count}" data-field="{id}" data-name="{key}" data-widget="CBI.ListValue"><label class="cbi-value-title" for="widget.{id}">{}</label><div class="cbi-value-field"><div id="{id}"><select id="widget.{id}" class="cbi-input-select"{disabled}>"#,
                    self.page.t(label)
                );
                for port in &f.ports {
                    let selected = if number(f.options.get(key)) == Some(port.id) {
                        " selected"
                    } else {
                        ""
                    };
                    let _ = write!(
                        out,
                        r#"<option value="{}"{selected}>{}</option>"#,
                        port.id,
                        escape(&port.label)
                    );
                }
                out.push_str("</select></div></div></div>");
                count += 1;
            }
        }
        out.push_str("</div></div>");
    }

    fn columns(&self, out: &mut String, ports: &Json) -> Vec<Column> {
        let p = self.page;
        let f = self.fabric;
        let mut columns = vec![
            Column {
                key: f.features.key().to_owned(),
                title: "VLAN ID".to_owned(),
                hint: p.t("Port status:"),
                html: p.t("Port status:"),
            },
            Column {
                key: "description".to_owned(),
                title: p.t("Description"),
                hint: String::new(),
                html: String::new(),
            },
        ];
        for port in &f.ports {
            let id = port.id;
            let name = escape(f.name);
            let (body, hint) = status(p, states(ports).get(usize::from(id)).unwrap_or(&Json::Null));
            columns.push(Column {
                key: id.to_string(),
                title: escape(&port.label),
                hint,
                html: format!(r#"<small data-switch="{name}" data-port="{id}">{body}</small>"#),
            });
        }
        out.push_str(r#"<thead class="thead cbi-section-thead">"#);
        for row in ["titles", "descr"] {
            let _ = write!(out, r#"<tr class="tr cbi-section-table-{row} anonymous">"#);
            for (i, c) in columns.iter().enumerate() {
                let content = if row == "titles" { &c.title } else { &c.html };
                let _ = write!(
                    out,
                    r#"<th class="th cbi-section-table-cell" data-widget="CBI.{}">{content}</th>"#,
                    widget(i)
                );
            }
            out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr>"#);
        }
        out.push_str("</thead>");
        columns
    }

    fn rows(&self, out: &mut String, cols: &[Column]) {
        let f = self.fabric;
        let disabled = self.disabled;
        let delete = self.page.t("Delete");
        let p = self.page;
        out.push_str(r#"<tbody class="tbody cbi-section-tbody">"#);
        if f.vlans.is_empty() {
            let _ = write!(
                out,
                r#"<tr class="tr cbi-section-table-row placeholder"><td class="td"><em>{}</em></td></tr>"#,
                p.t("This section contains no values yet")
            );
        }
        for &(sid, row) in &f.vlans {
            let _ = write!(
                out,
                r#"<tr id="cbi-network-{sid}" class="tr cbi-section-table-row" data-sid="{sid}" data-section-id="{sid}">"#
            );
            for (i, c) in cols.iter().enumerate() {
                let key = &c.key;
                let id = format!("cbid.network.{sid}.{key}");
                let _ = write!(
                    out,
                    r#"<td class="td cbi-value-field" data-title="{}" data-description="{}" data-name="{key}" data-widget="CBI.{}"><div id="cbi-network-{sid}-{key}" data-index="{i}" data-field="{id}"><div id="{id}">"#,
                    c.title,
                    c.hint,
                    widget(i)
                );
                if i < 2 {
                    let marker = if i == 0 { " data-vid" } else { "" };
                    let value = if i == 0 {
                        f.features.id(row)
                    } else {
                        text(row, key).unwrap_or("")
                    };
                    let _ = write!(
                        out,
                        r#"<input id="widget.{id}" type="text" class="cbi-input-text" value="{}"{marker}{disabled}>"#,
                        escape(value)
                    );
                } else {
                    let current = f.ports[i - 2].mode(row);
                    let _ = write!(
                        out,
                        r#"<select id="widget.{id}" class="cbi-input-select"{disabled}>"#
                    );
                    for (mode, value, label) in [
                        (Mode::Off, "", "off"),
                        (Mode::Untagged, "u", "untagged"),
                        (Mode::Tagged, "t", "tagged"),
                    ] {
                        let selected = if mode == current { " selected" } else { "" };
                        let _ = write!(
                            out,
                            r#"<option value="{value}"{selected}>{}</option>"#,
                            p.t(label)
                        );
                    }
                    out.push_str("</select>");
                }
                out.push_str("</div></div></td>");
            }
            let _ = write!(
                out,
                r#"<td class="td cbi-section-table-cell nowrap cbi-section-actions"><div><button title="{delete}" class="btn cbi-button cbi-button-remove" data-remove="{sid}"{disabled}>{delete}</button></div></td></tr>"#
            );
        }
        out.push_str("</tbody>");
    }

    fn render(&self, out: &mut String, ports: &Json) {
        self.settings(out);
        let sid = self.fabric.sid;
        let (min, max) = self.fabric.features.bounds;
        let _ = write!(
            out,
            r#"<div id="cbi-network-switch_vlan" class="cbi-section cbi-tblsection"><h3>{}</h3><table class="table cbi-section-table" data-min="{min}" data-max="{max}">"#,
            self.heading("VLANs on %q")
        );
        let cols = self.columns(out, ports);
        self.rows(out, &cols);
        let add = self.page.t("Add VLAN");
        let _ = write!(
            out,
            r#"</table><div class="cbi-section-create cbi-tblsection-create"><button class="cbi-button cbi-button-add" data-add="{sid}" title="{add}"{}>{add}</button></div></div>"#,
            self.disabled
        );
    }
}

fn widget(index: usize) -> &'static str {
    if index < 2 { "Value" } else { "ListValue" }
}

struct Column {
    key: String,
    title: String,
    hint: String,
    html: String,
}

pub(super) fn view(
    p: &Page,
    bus: &mut impl Call,
    s: &Session,
    snap: &Snapshot,
    writable: bool,
    notices: &[String],
) -> Result<String, Status> {
    let disabled = if writable { "" } else { " disabled" };
    let messages = message_set(
        p,
        &[
            "non-empty value",
            "Invalid VLAN ID given! Only unique IDs are allowed",
            "%s is untagged in multiple VLANs!",
            "value between %f and %f",
        ],
    );
    let mut out = format!(
        r#"<div id="view" data-switches data-token="{}" data-before="{}" data-messages="{messages}" data-dismiss="{}"><div id="cbi-network" class="cbi-map"><h2 name="content">{}</h2><div class="cbi-map-descr">{}</div>"#,
        escape(&s.token),
        snap.revision,
        p.t("Dismiss"),
        p.t("Switch"),
        description(p.lang.tr(INTRO))
    );
    for f in &snap.fabrics {
        let ports = if f.guessed {
            let warning = p.lang.tr(UNKNOWN).replacen("%q", f.name, 1);
            let _ = write!(
                out,
                r#"<input type="hidden" data-unknown value="{}">"#,
                escape(&warning)
            );
            Json::Null
        } else {
            query(bus, s, f.name, "getSwconfigPortState")?
        };
        Table {
            fabric: f,
            page: p,
            disabled,
        }
        .render(&mut out, &ports);
    }
    out.push_str("</div>");
    actions(p, disabled, &mut out);
    for notice in notices {
        let _ = write!(
            out,
            r#"<input type="hidden" data-migration value="{}">"#,
            escape(notice)
        );
    }
    out.push_str("</div>");
    Ok(out)
}
