//! Network → Firewall → IP Sets. Only fixed labels are interpreted as
//! descriptions. UCI values remain plain text in the table and editor.
use super::super::render::{actions, description, edit_actions, item, message_set};
use super::{FIELDS, Json, KINDS, Rows, entries, text};
use crate::page::{Page, escape};
use std::fmt::Write as _;

const TITLE: &str = "Firewall - IP sets";
const INTRO: &str = "firewall4 supports referencing and creating IP sets to simplify matching of large address lists without the need to create one rule per item to match. Port ranges in ipsets are unsupported by firewall4.<br />";
const HELP: &str = "Packet fields to match upon.<br />Syntax: <em>direction_datatype</em>. e.g.: <code>src_port, dest_net</code>.<br />Directions: <code>src, dst</code>. Datatypes: <code>ip, port, mac, net, set</code>.<br />Direction prefixes are optional.<br />*Note: datatype <code>set</code> is unsupported in fw4.";
const MATCHES: [(&str, &str); 12] = [
    ("ip", "ip: IP addr"),
    ("port", "port: Port"),
    ("mac", "mac: MAC addr"),
    ("net", "net: (sub)net"),
    ("src_ip", "src_ip: Source IP"),
    ("src_port", "src_port: Source Port"),
    ("src_mac", "src_mac: Source MAC addr"),
    ("src_net", "src_net: Source (sub)net"),
    ("dest_ip", "dest_ip: Destination IP"),
    ("dest_port", "dest_port: Destination Port"),
    ("dest_mac", "dest_mac: Destination MAC addr"),
    ("dest_net", "dest_net: Destination (sub)net"),
];
const VISIBLE: [&str; 6] = ["name", "family", "match", "entry", "loadfile", "enabled"];
const MESSAGES: &[&str] = &[
    "non-empty value",
    "Invalid set name",
    "One of the following: %s",
    "valid IP address or prefix",
    "valid MAC address",
    "Select file…",
    "File not accessible",
    "File",
    "Directory",
    "No entries in this directory",
    "Loading directory contents…",
    "Deselect",
    "Delete",
    "Do you really want to delete \"%s\" ?",
    "Do you really want to delete the \"%s\" directory recursively?",
    "Upload file…",
    "Browse…",
    "Filename",
    "Upload file",
    "Cancel",
    "A directory with the same name already exists.",
    "Overwrite existing file \"%s\" ?",
    "Upload request failed: %s",
    "Delete request failed: %s",
];
fn copy(key: &str) -> (&'static str, &'static str, &'static str) {
    match key {
        "name" => ("Name", "Value", ""),
        "comment" => ("Comment", "Value", ""),
        "family" => ("Family", "ListValue", ""),
        "match" => ("Packet Field Match", "DynamicList", HELP),
        "entry" => (
            "IPs/Networks/MACs",
            "DynamicList",
            "macaddr|ip[/cidr]<br />",
        ),
        "loadfile" => (
            "Include File",
            "FileSelect",
            "Path to file of CIDRs, subnets, host IPs, etc.<br />",
        ),
        "maxelem" => ("Max Entries", "Value", "up to 65536 entries."),
        "timeout" => (
            "Timeout",
            "Value",
            "Unit: seconds. Default <code>0</code> means the entry is added permanently to the set.<br />Max: 2147483 seconds.",
        ),
        "counters" => (
            "Counters",
            "FlagValue",
            "Enables packet and byte count tracking for the set.",
        ),
        _ => ("Enabled", "FlagValue", ""),
    }
}

fn control(out: &mut String, p: &Page, k: &str, disabled: &str) {
    match k {
        "family" => {
            let _ = write!(
                out,
                r#"<div><select class="cbi-input-select"{disabled}><option value="any">{}</option><option value="ipv4" selected>{}</option><option value="ipv6">{}</option></select></div>"#,
                p.t("IPv4 and IPv6"),
                p.t("IPv4"),
                p.t("IPv6")
            );
        }
        "match" => {
            let _ = write!(
                out,
                r#"<div class="cbi-dynlist"{disabled}><div class="add-item control-group"><div class="cbi-dropdown" optional tabindex="0"{disabled}><ul tabindex="-1"><li placeholder selected display="0">{}</li>"#,
                p.t("-- Please choose --")
            );
            for (value, label) in MATCHES {
                item(out, value, "", &p.t(label))
            }
            let _ = write!(
                out,
                r#"<li data-value="-" unselectable><input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{disabled}></li></ul><span class="more" tabindex="-1">···</span><span class="open" tabindex="-1">▾</span><div></div></div></div></div>"#,
                p.t("-- custom --")
            );
        }
        "entry" => super::super::render::dynlist(out, "ipset-entry", disabled, None),
        "loadfile" => {
            let _ = write!(
                out,
                r#"<div><button class="btn open-file-browser"{disabled}>{}</button><div class="cbi-filebrowser"></div><input type="hidden"></div>"#,
                p.t("Select file…")
            );
        }
        "counters" => {
            let _ = write!(
                out,
                r#"<div class="cbi-checkbox"><input type="checkbox" value="1"{disabled}><label></label></div>"#
            );
        }
        _ => {
            let placeholder = match k {
                "name" => p.t("Unnamed set"),
                "comment" => p.t("Comment"),
                "timeout" => String::from("0"),
                _ => String::new(),
            };
            let _ = write!(
                out,
                r#"<div><input type="text" class="cbi-input-text" placeholder="{placeholder}"{disabled}></div>"#
            );
        }
    }
}

fn modal(out: &mut String, p: &Page, disabled: &str) {
    let _ = write!(
        out,
        r#"<template id="ipset-edit"><h4>{}</h4><div class="cbi-map"><div class="cbi-section"><div class="cbi-section-node">"#,
        p.t(TITLE)
    );
    for k in FIELDS {
        let (title, widget, hint) = copy(k);
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="{k}" data-widget="CBI.{widget}"><label class="cbi-value-title">{}</label><div class="cbi-value-field">"#,
            p.t(title)
        );
        control(out, p, k, disabled);
        if !hint.is_empty() {
            let _ = write!(
                out,
                r#"<div class="cbi-value-description">{}</div>"#,
                description(p.lang.tr(hint))
            );
        }
        out.push_str("</div></div>");
    }
    let _ = write!(
        out,
        r#"</div></div></div><div class="button-row"><button class="btn cbi-button">{}</button> <button class="btn cbi-button cbi-button-positive important"{disabled}>{}</button></div></template>"#,
        p.t("Dismiss"),
        p.t("Save")
    );
}

fn cell(out: &mut String, p: &Page, id: &str, row: &Json, key: &str, disabled: &str) {
    let (title, _, help) = copy(key);
    let value = match row.get(key) {
        Some(Json::Array(v)) => v
            .iter()
            .filter_map(Json::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        _ => text(row, key).unwrap_or_default().to_owned(),
    };
    let raw = if value.is_empty() {
        "null".to_owned()
    } else {
        escape(&value)
    };
    let widget = if key == "enabled" {
        "FlagValue"
    } else {
        "DummyValue"
    };
    let hint = p
        .lang
        .tr(help)
        .replace("<br />", "\n")
        .replace("<em>", "")
        .replace("</em>", "")
        .replace("<code>", "")
        .replace("</code>", "");
    let _ = write!(
        out,
        r#"<td class="td cbi-value-field" data-title="{}" data-description="{}" data-name="{key}" data-widget="CBI.{widget}" data-raw="{raw}">"#,
        p.t(title),
        escape(hint.trim_end())
    );
    if key == "enabled" {
        let checked = if matches!(value.as_str(), "" | "1") {
            " checked"
        } else {
            ""
        };
        let _ = write!(
            out,
            r#"<div><div class="cbi-checkbox"><input type="checkbox" value="1" id="enabled-{id}"{checked}{disabled}><label for="enabled-{id}"></label></div></div>"#
        );
    } else if value.is_empty() {
        let _ = write!(out, "<em>{}</em>", p.t("none"));
    } else {
        out.push_str(&raw);
    }
    out.push_str("</td>");
}

pub(super) fn view(p: &Page, rows: &Rows, values: &Json, token: &str, write: bool) -> String {
    let disabled = if write { "" } else { " disabled" };
    let mut out = format!(
        r#"<div id="view" data-ipsets data-token="{}" data-before="{}" data-values="{}" data-messages="{}"><div id="cbi-firewall" class="cbi-map"><h2 name="content">{}</h2><div class="cbi-map-descr">{}</div><div id="cbi-firewall-fwver" class="cbi-section"><div class="cbi-section-descr">{}</div></div><div id="cbi-firewall-ipset" class="cbi-section cbi-tblsection" data-grid="ipset"><h3>{}</h3><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles anonymous">"#,
        escape(token),
        rows.revision(KINDS),
        escape(&values.to_compact()),
        message_set(p, MESSAGES),
        p.t(TITLE),
        description(p.lang.tr(INTRO)),
        p.t("Your device runs firewall4."),
        p.t("IP Sets")
    );
    for k in VISIBLE {
        let (title, widget, _) = copy(k);
        let _ = write!(
            out,
            r#"<th class="th cbi-section-table-cell" data-widget="CBI.{widget}" data-name="{k}" data-sortable-row>{}</th>"#,
            p.t(title)
        );
    }
    out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr></thead><tbody class="tbody cbi-section-tbody">"#);
    let mut empty = true;
    for (id, row) in entries(rows) {
        empty = false;
        let _ = write!(
            out,
            r#"<tr id="cbi-firewall-{id}" class="tr cbi-section-table-row" data-sid="{id}" data-section-id="{id}">"#
        );
        for k in VISIBLE {
            cell(&mut out, p, id, row, k, disabled);
        }
        edit_actions(p, disabled, &mut out, true);
    }
    if empty {
        let _ = write!(
            out,
            r#"<tr class="tr cbi-section-table-row placeholder"><td class="td"><em>{}</em></td></tr>"#,
            p.t("This section contains no values yet")
        );
    }
    let add = p.t("Add");
    let _ = write!(
        out,
        r#"</tbody></table><div class="cbi-section-create cbi-tblsection-create"><button class="cbi-button cbi-button-add" title="{add}"{disabled}>{add}</button></div></div></div>"#
    );
    actions(p, disabled, &mut out);
    modal(&mut out, p, disabled);
    out.push_str("</div>");
    out
}
