//! A modal owns its drafts and per-mode channel choices. Polling can
//! replace the status badge, but must not touch the form or QR preview.
use super::super::files;
use super::{
    Action, Array, Editor, attr, child, choices, dialog, items, qr, send, value, widgets, wireless,
};
use js_sys::{Object, Reflect};
use std::collections::BTreeMap;
use wasm_bindgen::JsValue;
use web_sys::Element;

fn frequency(panel: &Element, initial: bool) -> Result<(), JsValue> {
    let group = child(panel, "[data-name=_freq]")?;
    let mut mode = String::new();
    let mut band = String::new();
    for name in ["mode", "band", "htmode", "channel"] {
        let menu = child(&group, &format!("select.{name}"))?;
        if name != "mode" {
            let parent = if name == "channel" { &band } else { &mode };
            if menu.get_attribute("data-parent").as_ref() != Some(parent) {
                if let Some(previous) = menu.get_attribute("data-parent")
                    && let Some(template) =
                        group.query_selector(&format!("template[data-{name}='{previous}']"))?
                {
                    template.set_attribute("data-saved", &value(&menu)?)?;
                }
                let template =
                    group.query_selector(&format!("template[data-{name}='{parent}']"))?;
                menu.set_inner_html(
                    &template
                        .as_ref()
                        .map(Element::inner_html)
                        .unwrap_or_default(),
                );
                if let Some(saved) = template.and_then(|t| t.get_attribute("data-saved")) {
                    dialog::set(&menu, "value", &saved.into())?;
                }
                menu.set_attribute("data-parent", parent)?;
            }
        }
        if initial {
            let current = attr(&menu, "data-initial")?;
            if name != "channel" || !current.is_empty() {
                dialog::set(&menu, "value", &current.into())?
            }
        }
        let parent = menu.parent_element().ok_or(JsValue::NULL)?;
        let hidden = menu.query_selector_all("option")?.length() <= 1;
        parent.set_attribute(
            "style",
            if hidden {
                "float:left;margin-right:3px;display:none"
            } else {
                "float:left;margin-right:3px"
            },
        )?;
        if name == "mode" {
            mode = value(&menu)?
        }
        if name == "band" {
            band = value(&menu)?
        }
    }
    let indoor = group
        .query_selector(".channel option:checked[data-indoor]")?
        .is_some();
    child(&group, ".restricted_channel")?
        .set_attribute("style", if indoor { "" } else { "display:none" })
}

fn select_tab(section: &Element, name: &str) -> Result<(), JsValue> {
    for tab in items(section, ".cbi-tabmenu > li[data-tab]")? {
        tab.set_class_name(if attr(&tab, "data-tab")? == name {
            "cbi-tab"
        } else {
            "cbi-tab-disabled"
        });
    }
    for pane in items(section, "div[data-tab]")? {
        pane.set_attribute(
            "data-tab-active",
            if attr(&pane, "data-tab")? == name {
                "true"
            } else {
                "false"
            },
        )?;
    }
    Ok(())
}

pub(super) fn tab(_panel: &Element, el: &Element) -> Result<(), JsValue> {
    if let Some(tab) = el.closest("li[data-tab]")? {
        let section = tab.closest("[data-role]")?.ok_or(JsValue::NULL)?;
        select_tab(&section, &attr(&tab, "data-tab")?)?;
    }
    Ok(())
}

fn tabs(panel: &Element) -> Result<(), JsValue> {
    for section in items(panel, "[data-role]")? {
        let mut first = None;
        let mut selected = false;
        for tab in items(&section, ".cbi-tabmenu > li[data-tab]")? {
            let name = attr(&tab, "data-tab")?;
            let empty = section
                .query_selector(&format!("div[data-tab='{name}'] > .cbi-value:not(.hidden)"))?
                .is_none();
            if empty {
                tab.set_attribute("style", "display:none")?
            } else {
                tab.remove_attribute("style")?;
                selected |= tab.class_list().contains("cbi-tab");
                first.get_or_insert(name);
            }
        }
        if !selected && let Some(name) = first {
            select_tab(&section, &name)?
        }
    }
    Ok(())
}

fn read(field: &Element) -> Result<JsValue, JsValue> {
    if field.query_selector(".cbi-dynlist")?.is_some() {
        return widgets::field_value(field);
    }
    if let Some(menu) = field.query_selector(".cbi-dropdown")? {
        return choices::read(&menu);
    }
    if field.query_selector(".cbi-filebrowser")?.is_some() {
        return Ok(value(&child(
            field,
            ".cbi-value-field > div > input[type=hidden]",
        )?)?
        .into());
    }
    widgets::field_value(field)
}

fn snapshot(panel: &Element) -> Result<BTreeMap<String, String>, JsValue> {
    let mut data = BTreeMap::new();
    for name in [
        "mode",
        "encryption",
        "ppsk",
        "macfilter",
        "rxldpc",
        "ieee80211w",
        "ieee80211r",
        "ieee80211k",
        "ca_cert_usesystem",
        "ca_cert2_usesystem",
        "auth",
        "eap_type",
        "ocv",
    ] {
        if let Some(field) = panel.query_selector(&format!("[data-name='{name}']"))? {
            data.insert(
                name.to_string(),
                read(&field)?.as_string().ok_or(JsValue::NULL)?,
            );
        }
    }
    for class in ["band", "htmode", "channel"] {
        data.insert(
            class.into(),
            value(&child(panel, &format!("[data-name=_freq] select.{class}"))?)?,
        );
    }
    let enc = data.get("encryption").cloned().unwrap_or_default();
    let eht = data.get("htmode").is_some_and(|s| s.starts_with("EHT"));
    let group = child(panel, "[data-role=interface]")?;
    if panel.has_attribute("data-auto-pmf")
        && let Some(old) = group.get_attribute("data-auth")
        && old != enc
    {
        let setting = wireless::protected_default(&enc);
        dialog::set(
            &child(panel, "[data-name=ieee80211w] select")?,
            "value",
            &setting.into(),
        )?;
        data.insert("ieee80211w".into(), setting.into());
    }
    let compat = eht && enc == "sae-compat";
    if let Some(old) = group.get_attribute("data-compat")
        && old != compat.to_string()
    {
        for key in ["gcmp256", "sae_ext_key"] {
            dialog::set(
                &child(panel, &format!("[data-name={key}] input"))?,
                "checked",
                &compat.into(),
            )?;
        }
    }
    group.set_attribute("data-compat", &compat.to_string())?;
    group.set_attribute("data-auth", &enc)?;
    Ok(data)
}

fn mark(owner: &Editor, field: &Element, error: Option<&str>) -> Result<(), JsValue> {
    let Some(target) = field.query_selector(
        ".cbi-dropdown,.cbi-input-select,.cbi-input-text,.cbi-input-password,input[type=checkbox]",
    )?
    else {
        return Ok(());
    };
    target
        .class_list()
        .toggle_with_force("cbi-input-invalid", error.is_some())?;
    if let Some(error) = error {
        target.set_attribute("data-tooltip", &owner.tr(error))?;
        target.set_attribute("data-tooltip-style", "error")
    } else {
        target.remove_attribute("data-tooltip")?;
        target.remove_attribute("data-tooltip-style")
    }
}

fn problem(
    key: &str,
    raw: &JsValue,
    form: &BTreeMap<String, String>,
    bundle: bool,
) -> Option<&'static str> {
    let get = |name: &str| form.get(name).map(String::as_str);
    let val = raw.as_string().unwrap_or_default();
    match key {
        "encryption" => wireless::incompatible(get("mode")?, &val, ""),
        "ocv" if val == "2" && !matches!(get("mode"), Some("ap" | "ap-wds")) => {
            Some("Workaround mode can only be used when acting as an access point.")
        }
        "auth"
            if matches!(val.as_str(), "PAP" | "CHAP" | "MSCHAP" | "MSCHAPV2")
                && get("eap_type") != Some("ttls") =>
        {
            Some("This authentication type is not applicable to the selected EAP method.")
        }
        "ca_cert_usesystem" | "ca_cert2_usesystem" if !bundle && val == "1" => {
            Some("This option cannot be used because the ca-bundle package is not installed.")
        }
        "mesh_rssi_threshold" if val.is_empty() => Some("non-empty value"),
        _ if Array::is_array(raw) => Array::from(raw)
            .iter()
            .find_map(|v| wireless::option_problem(key, &v.as_string()?)),
        _ => wireless::option_problem(key, &val),
    }
}

fn visit(owner: &Editor, panel: &Element, submit: bool) -> Result<Option<Array>, JsValue> {
    let data = snapshot(panel)?;
    let bundle = attr(panel, "data-ca")? == "true";
    let mut valid = true;
    let values = Array::new();
    for section in items(panel, "[data-role]")? {
        let device = attr(&section, "data-role")? == "radio";
        let fields = Object::new();
        if device && submit {
            for name in ["mode", "band", "channel", "htmode"] {
                let menu = child(&section, &format!("[data-name=_freq] select.{name}"))?;
                let key = if name == "mode" { "_mode" } else { name };
                Reflect::set(&fields, &key.into(), &value(&menu)?.into())?;
            }
        }
        for field in items(&section, ".cbi-value[data-field][data-name]")? {
            let key = attr(&field, "data-name")?;
            let active = wireless::visible(&key, |name| data.get(name).map(String::as_str));
            let was = field.class_list().contains("hidden");
            if was == active {
                field.class_list().toggle_with_force("hidden", !active)?;
            }
            if active {
                let val = read(&field)?;
                let error = problem(&key, &val, &data, bundle);
                valid &= error.is_none();
                mark(owner, &field, error)?;
                if submit {
                    Reflect::set(&fields, &key.into(), &val)?;
                }
            } else if !was {
                mark(owner, &field, None)?
            }
        }
        values.push(&fields);
    }
    tabs(panel)?;
    widgets::sync_errors(owner, panel)?;
    Ok(valid.then_some(values))
}

pub(super) fn initialize(owner: &Editor, panel: &Element) -> Result<(), JsValue> {
    for field in items(panel, "[data-widget='CBI.FileSelect']")? {
        let path = value(&child(&field, "input[type=hidden]")?)?;
        let bytes = field
            .query_selector("[data-bytes]")?
            .and_then(|el| el.get_attribute("data-bytes"))
            .and_then(|v| v.parse().ok());
        files::select(owner, &field, &path, bytes)?;
    }
    frequency(panel, true)?;
    qr::icon(panel)?;
    visit(owner, panel, false).map(drop)
}

pub(super) fn update(owner: &Editor, panel: &Element) -> Result<(), JsValue> {
    frequency(panel, false)?;
    visit(owner, panel, false).map(drop)
}

pub(super) fn clicked(owner: &Editor, panel: &Element, el: &Element) -> Result<(), JsValue> {
    if let Some(field) = el.closest("[data-widget='CBI.FileSelect']")? {
        files::click(owner, &field, el)?;
        return update(owner, panel);
    }
    Ok(())
}

pub(super) fn action(
    owner: &Editor,
    panel: &Element,
    button: &Element,
    op: &str,
) -> Result<(), JsValue> {
    if !matches!(op, "store" | "toggle") {
        return Ok(());
    }
    let Some(values) = visit(owner, panel, true)? else {
        return Ok(());
    };
    let mut command = attr(panel, "data-command")?;
    let apply = if op == "toggle" {
        command.push_str("-toggle");
        Some(Action::Unchecked)
    } else {
        None
    };
    let payload = Array::of3(&command.into(), &attr(panel, "data-edit")?.into(), &values);
    send(owner, button, &payload, apply)
}
