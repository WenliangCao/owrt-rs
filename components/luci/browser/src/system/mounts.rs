//! Keep the mount table, inline UCI toggles and active modal distinct.
//! Only an explicit press on one of three action buttons submits an operation.
use super::{
    Editor, attr, child, choices,
    dialog::{encode, set},
    value,
    widgets::{checked, items},
};
use crate::{notice, value::Value};
use js_sys::{Array, Object, Reflect, encode_uri_component};
use wasm_bindgen::JsValue;
use web_sys::Element;

fn choice(panel: &Element, key: &str) -> Result<String, JsValue> {
    value(&child(panel, &format!("[data-name={key}] .cbi-dropdown"))?)
}

pub(super) fn dependencies(panel: &Element) -> Result<(), JsValue> {
    let uuid = !choice(panel, "uuid")?.is_empty();
    let label = !choice(panel, "label")?.is_empty();
    for (key, hidden) in [("label", uuid), ("device", uuid || label)] {
        child(panel, &format!("[data-name={key}]"))?
            .class_list()
            .toggle_with_force("hidden", hidden)?;
    }
    if let Some(notice) = panel.query_selector("[data-name=__notice]")? {
        notice
            .class_list()
            .toggle_with_force("hidden", choice(panel, "target")? != "/")?;
    }
    Ok(())
}

fn tab_state(panel: &Element) -> Option<(web_sys::Storage, String)> {
    let storage = web_sys::window()?.session_storage().ok()??;
    let id = panel.get_attribute("data-edit")?;
    Some((storage, format!("luci-rs.tabs.mounts.{id}")))
}

pub(super) fn select(panel: &Element, tab: &str) -> Result<(), JsValue> {
    crate::tabs::select(panel, tab, false)?;
    if let Some((storage, key)) = tab_state(panel) {
        let _ = storage.set_item(&key, tab);
    }
    Ok(())
}

pub(super) fn fill(
    panel: &Element,
    button: &Element,
    kind: &str,
    id: &str,
    values: &Value,
) -> Result<(), JsValue> {
    if kind == "mount" {
        child(panel, ".cbi-section-node")?.set_attribute("data-initialized", "true")?;
        if let Some((storage, key)) = tab_state(panel)
            && storage.get_item(&key).ok().flatten().as_deref() == Some("advanced")
        {
            crate::tabs::select(panel, "advanced", false)?;
        }
    }
    for field in items(panel, ".cbi-value")? {
        let key = attr(&field, "data-name")?;
        let input = values.get(&key);
        let widget = format!("widget.cbid.fstab.{id}.{key}");
        let node = if let Some(menu) = field.query_selector(".cbi-dropdown")? {
            choices::fill(&menu, &input)?;
            menu
        } else if let Some(control) = field.query_selector("select,input")? {
            if key == "enabled" {
                let enabled = if let Some(row) = button.closest("tr[data-sid]")? {
                    checked(&child(&row, "input[type=checkbox]")?)?
                } else {
                    kind == "mount"
                };
                set(&control, "checked", &enabled.into())?;
                child(&field, ".cbi-checkbox label")?.set_attribute("for", &widget)?;
            } else {
                let raw = input.raw();
                if key == "fstype"
                    && !raw.is_empty()
                    && !items(&control, "option")?
                        .iter()
                        .any(|opt| value(opt).ok().as_ref() == Some(&raw))
                {
                    let option = panel
                        .owner_document()
                        .ok_or(JsValue::NULL)?
                        .create_element("option")?;
                    option.set_attribute("value", &raw)?;
                    option.set_text_content(Some(&raw));
                    control.append_child(&option)?;
                }
                set(&control, "value", &raw.into())?;
            }
            control
        } else {
            continue;
        };
        node.set_id(&widget);
        child(&field, ".cbi-value-title")?.set_attribute("for", &widget)?;
    }
    dependencies(panel)
}

pub(super) fn read(panel: &Element) -> Result<JsValue, JsValue> {
    let fields = Object::new();
    let enabled = checked(&child(panel, "input[type=checkbox]")?)?;
    Reflect::set(&fields, &"enabled".into(), &enabled.into())?;
    let mut source = ("", String::new());
    for key in ["uuid", "label", "device"] {
        let raw = choice(panel, key)?;
        if !raw.is_empty() {
            source = (key, raw);
            break;
        }
    }
    Reflect::set(&fields, &"match".into(), &source.0.into())?;
    Reflect::set(&fields, &"value".into(), &source.1.into())?;
    if attr(panel, "data-kind")? == "mount" {
        let target = choice(panel, "target")?;
        Reflect::set(&fields, &"target".into(), &target.into())?;
        for key in ["options", "fstype"] {
            let el = child(
                panel,
                &format!("[data-name={key}] input,[data-name={key}] select"),
            )?;
            Reflect::set(&fields, &key.into(), &value(&el)?.into())?;
        }
    }
    Ok(fields.into())
}

pub(super) fn pack(view: &Element, moves: &Array, edit: &Array) -> Result<Array, JsValue> {
    let globals = Array::new();
    for section in items(view, "[data-global]")? {
        let flags = Object::new();
        for field in items(&section, "input[data-flag]")? {
            Reflect::set(
                &flags,
                &attr(&field, "data-flag")?.into(),
                &checked(&field)?.into(),
            )?;
        }
        globals.push(&Array::of2(&attr(&section, "data-global")?.into(), &flags));
    }
    let enabled = Array::new();
    for row in items(view, "tr[data-sid]")? {
        let on = checked(&child(&row, "input[type=checkbox]")?)?;
        enabled.push(&Array::of2(&attr(&row, "data-sid")?.into(), &on.into()));
    }
    let cmd = Array::of3(
        &"save".into(),
        &Object::from_entries(&globals)?.into(),
        &Object::from_entries(&enabled)?.into(),
    );
    cmd.push(moves);
    if edit.get(0).as_string().as_deref() == Some("save") {
        cmd.push(&Array::new());
    } else {
        cmd.push(edit);
    }
    Ok(cmd)
}

pub(super) fn run(editor: &Editor, el: &Element) -> Result<(), JsValue> {
    let op = attr(el, "data-run")?;
    let cmd = Array::of1(&op.clone().into());
    if op == "unmount" {
        cmd.push(&attr(el, "data-device")?.into());
        cmd.push(&attr(el, "data-mount")?.into());
    }
    let before = String::from(encode_uri_component(&attr(&editor.view, "data-before")?));
    let body = format!("before={before}&command={}", encode(&cmd)?);
    let view = editor.view.clone();
    editor.request(el, &body, move |reply| {
        let code = reply.parse::<i64>().map_err(|_| JsValue::NULL)?;
        if code != 0 {
            let message = if op == "mount" {
                attr(&view, "data-failure")?
                    .replace("%d", &code.to_string())
                    .replace("<em>", "")
                    .replace("</em>", "")
            } else {
                format!(
                    "{} ({code})",
                    Value(js_sys::JSON::parse(&attr(&view, "data-messages")?)?)
                        .get("Request failed")
                        .raw()
                )
            };
            return notice::show(&view, &message, notice::Kind::Plain);
        }
        web_sys::window().ok_or(JsValue::NULL)?.location().reload()
    })
}
