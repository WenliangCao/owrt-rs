//! One tag template per dialog; a port/VLAN cell carries only its state.
//! Port labels and speed are resolved from this session's links.
use super::{Json, Page, display::reported, escape, flag, form::Form, string, text, vlans};
use crate::bus::object;
use std::fmt::Write as _;

fn port(page: &Page, name: &str, dev: &Json) -> Json {
    let link = dev.get("link").unwrap_or(&Json::Null);
    let connected = reported(link.get("carrier"));
    let mut title = String::new();
    let status = match (connected, link.get("speed"), text(link, "duplex")) {
        (None, _, _) => page.lang.tr("Unknown").to_owned(),
        (Some(false), _, _) => page.lang.tr("no link").to_owned(),
        (Some(true), Some(Json::Int(speed)), Some(duplex @ ("full" | "half")))
            if *speed > 0 && *speed < i64::from(u32::MAX) =>
        {
            // rpcd exports the kernel's unknown speed (-1) as a u32.
            let full = duplex == "full";
            title = format!(
                "{}, {speed} MBit/s, {}",
                page.lang.tr("Connected"),
                page.lang
                    .tr(if full { "full-duplex" } else { "half-duplex" })
            );
            format!("{speed}{}", if full { "FD" } else { "HD" })
        }
        (Some(true), _, _) => page.lang.tr("Connected").to_owned(),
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
        ("carrier", connected.map_or(Json::Null, Json::Bool)),
        ("icon", string(icon)),
    ])
}

pub(super) fn render(f: &Form, out: &mut String, name: &str, row: &Json) {
    let ports = vlans::ports(&f.cfg.network, name, row);
    let columns = Json::Array(
        ports
            .iter()
            .map(|n| port(f.page, n, f.live.links.device(n)))
            .collect(),
    );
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
        r#"<div class="cbi-value" data-name="bridge-vlan" data-widget="CBI.ContainerValue"><div id="cbi-network-bridge-vlan" class="cbi-section cbi-tblsection" style="overflow:auto hidden;padding-top:1em" data-vlans="{data}" data-unknown="{}" data-conflict="{}"><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles anonymous"><th class="{cell}" data-widget="CBI.Value">{label}</th><th class="{cell}" data-widget="CBI.FlagValue">{local}</th><th class="{cell} cbi-section-actions"></th></tr><tr class="tr cbi-section-table-descr anonymous"><th class="{cell}" data-widget="CBI.Value"></th><th class="{cell}" data-widget="CBI.FlagValue"></th><th class="{cell} cbi-section-actions"></th></tr></thead><tbody class="tbody cbi-section-tbody"><tr class="tr cbi-section-table-row placeholder"><td class="td"><em>{}</em></td></tr></tbody></table><div class="cbi-section-create cbi-tblsection-create"><button class="cbi-button cbi-button-add" data-op="vlan-add" title="{add}"{muted}>{add}</button></div>"#,
        f.page.t("Unknown"),
        f.page.t("The VLAN ID must be unique"),
        f.page.t("This section contains no values yet")
    );
    let _ = write!(
        out,
        r#"<template data-row><tr class="tr cbi-section-table-row"><td class="td cbi-value-field" data-title="{label}" data-name="vlan" data-widget="CBI.Value"><div><div style="width:5em"><input type="text" class="cbi-input-text" aria-label="{label}" inputmode="numeric"{muted}></div></div></td><td class="td cbi-value-field" data-title="{local}" data-name="local" data-widget="CBI.FlagValue"><div><div class="cbi-checkbox"><input type="checkbox" aria-label="{local}" value="1"{muted}><label></label></div></div></td><td class="td cbi-section-table-cell nowrap cbi-section-actions"><div><button title="{delete}" class="btn cbi-button cbi-button-remove" data-op="vlan-remove"{muted}>{delete}</button></div></td></tr></template><template data-cell><td class="td cbi-value-field"><div><div style="display:inline-block"><div class="cbi-dropdown" multiple tabindex="0" style="min-width:4em"{muted}><ul tabindex="-1">"#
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Theme, i18n::Catalog};
    use owrt_ubus::json::parse;

    #[test]
    fn vlan_badges_distinguish_missing_down_and_unknown_speed() {
        let page = Page {
            requested_path: super::super::PATH,
            lang: &Catalog::read(String::new()),
            theme: Theme::Auto,
            host: "router",
            recovery: false,
        };
        for (device, expected, carrier) in [
            (r#"{}"#, "Unknown", Json::Null),
            (
                r#"{"link":{"carrier":false,"speed":1000,"duplex":"full"}}"#,
                "no link",
                Json::Bool(false),
            ),
            (
                r#"{"link":{"carrier":true,"speed":1000,"duplex":"full"}}"#,
                "1000FD",
                Json::Bool(true),
            ),
            (
                r#"{"link":{"carrier":true,"speed":100,"duplex":"half"}}"#,
                "100HD",
                Json::Bool(true),
            ),
            (
                r#"{"link":{"carrier":true,"speed":4294967295,"duplex":"full"}}"#,
                "Connected",
                Json::Bool(true),
            ),
            (
                r#"{"link":{"carrier":true,"speed":10,"duplex":"unknown"}}"#,
                "Connected",
                Json::Bool(true),
            ),
        ] {
            let model = port(&page, "lan1", &parse(device).unwrap());
            assert_eq!(text(&model, "status"), Some(expected));
            assert_eq!(model.get("carrier"), Some(&carrier));
        }
    }
}
