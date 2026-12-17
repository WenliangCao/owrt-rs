//! One tag template per dialog; a port/VLAN cell carries only its state.
//! Port labels and speed are resolved from this session's links.
use super::{Json, escape, flag, form::Form, string, text, vlans};
use crate::bus::object;
use std::fmt::Write as _;

fn port(f: &Form, name: &str) -> Json {
    let dev = f.live.links.device(name);
    let connected = flag(dev, "carrier");
    let mut title = String::new();
    let status = if !connected {
        f.page.lang.tr("no link").to_string()
    } else if let Some(Json::Int(speed)) = dev.get("speed")
        && *speed > 0
        && let Some(duplex) = text(dev, "duplex")
    {
        let full = duplex == "full";
        title = format!(
            "{}, {speed} MBit/s, {}",
            f.page.lang.tr("Connected"),
            f.page
                .lang
                .tr(if full { "full-duplex" } else { "half-duplex" })
        );
        format!("{speed}{}", if full { "FD" } else { "HD" })
    } else {
        f.page.lang.tr("Connected").to_string()
    };
    let icon = if flag(dev, "wireless") {
        "wifi"
    } else {
        "ethernet"
    };
    object([
        ("name", string(name)),
        ("title", string(title)),
        ("status", string(status)),
        ("carrier", Json::Bool(connected)),
        ("icon", string(icon)),
    ])
}

pub(super) fn render(f: &Form, out: &mut String, name: &str, row: &Json) {
    let ports = vlans::ports(&f.cfg.network, name, row);
    let columns = Json::Array(ports.iter().map(|n| port(f, n)).collect());
    let rows = Json::Array(
        vlans::entries(&f.cfg.network, name)
            .map(|(id, row)| {
                let membership = ports
                    .iter()
                    .map(|name| string(vlans::membership(row, name).key()))
                    .collect();
                object([
                    ("sid", string(id)),
                    ("vid", string(text(row, "vlan").unwrap_or_default())),
                    ("local", Json::Bool(text(row, "local") != Some("0"))),
                    ("states", Json::Array(membership)),
                ])
            })
            .collect(),
    );
    let model = object([("ports", columns), ("rows", rows)]);
    let data = escape(&String::from_utf8_lossy(&model.to_bytes()));
    let label = f.page.t("VLAN ID");
    let local = f.page.t("Local");
    let delete = f.page.t("Delete");
    let add = f.page.t("Add");
    let muted = f.disabled;
    let cell = "th cbi-section-table-cell left middle";
    let _ = write!(
        out,
        r#"<div class="cbi-value" data-name="bridge-vlan" data-widget="CBI.ContainerValue"><div id="cbi-network-bridge-vlan" class="cbi-section cbi-tblsection" style="overflow:auto hidden;padding-top:1em" data-vlans="{data}" data-down="{}" data-conflict="{}"><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles anonymous"><th class="{cell}" data-widget="CBI.Value">{label}</th><th class="{cell}" data-widget="CBI.FlagValue">{local}</th><th class="{cell} cbi-section-actions"></th></tr><tr class="tr cbi-section-table-descr anonymous"><th class="{cell}" data-widget="CBI.Value"></th><th class="{cell}" data-widget="CBI.FlagValue"></th><th class="{cell} cbi-section-actions"></th></tr></thead><tbody class="tbody cbi-section-tbody"><tr class="tr cbi-section-table-row placeholder"><td class="td"><em>{}</em></td></tr></tbody></table><div class="cbi-section-create cbi-tblsection-create"><button class="cbi-button cbi-button-add" data-op="vlan-add" title="{add}"{muted}>{add}</button></div>"#,
        f.page.t("no link"),
        f.page.t("The VLAN ID must be unique"),
        f.page.t("This section contains no values yet")
    );
    let _ = write!(
        out,
        r#"<template data-row><tr class="tr cbi-section-table-row"><td class="td cbi-value-field" data-title="{label}" data-name="vlan" data-widget="CBI.Value"><div><div style="width:5em"><input type="text" class="cbi-input-text"{muted}></div></div></td><td class="td cbi-value-field" data-title="{local}" data-name="local" data-widget="CBI.FlagValue"><div><div class="cbi-checkbox"><input type="checkbox" value="1"{muted}><label></label></div></div></td><td class="td cbi-section-table-cell nowrap cbi-section-actions"><div><button title="{delete}" class="btn cbi-button cbi-button-remove" data-op="vlan-remove"{muted}>{delete}</button></div></td></tr></template><template data-cell><td class="td cbi-value-field"><div><div style="display:inline-block"><div class="cbi-dropdown" multiple tabindex="0" style="min-width:4em"{muted}><ul tabindex="-1">"#
    );
    for (key, short, title) in [
        ("-", "—", "Not Member"),
        ("u", "U", "Untagged"),
        ("t", "T", "Tagged"),
        ("*", "*", "Is Primary VLAN"),
    ] {
        let title = escape(f.page.lang.context(title, "VLAN port state"));
        let _ = write!(
            out,
            r#"<li data-value="{key}"><form><input type="checkbox" tabindex="-1"></form><label><span class="hide-open" style="font-family:monospace">{short}</span><span class="hide-close">{title}</span></label></li>"#
        );
    }
    super::super::render::dropdown_end(out, "");
    out.push_str("</div></div></td></template></div></div>");
}
