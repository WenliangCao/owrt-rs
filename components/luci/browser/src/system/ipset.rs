//! A modal is a projection, never a cloned UCI section. Lists keep
//! display labels separate from the values sent back to the server.
use super::{Editor, attr, child, dialog::set, files, value, widgets};
use crate::{changes, value::Value};
use js_sys::{Array, Object, Reflect};
use wasm_bindgen::JsValue;
use web_sys::Element;

fn add(list: &Element, key: &str, flash: bool) -> Result<(), JsValue> {
    if flash && widgets::names(list)?.iter().any(|k| k == key) {
        return Ok(());
    }
    let label = widgets::items(list, ".cbi-dropdown li[data-value]")?
        .into_iter()
        .find(|e| e.get_attribute("data-value").as_deref() == Some(key))
        .and_then(|e| e.text_content());
    widgets::append(list, key, label.as_deref().unwrap_or(key), flash)
}

pub(super) fn fill(
    form: &Editor,
    panel: &Element,
    id: &str,
    values: &Value,
) -> Result<(), JsValue> {
    for field in widgets::items(panel, ".cbi-value")? {
        let key = attr(&field, "data-name")?;
        let data = values.get(&key);
        let control = child(&field, ".cbi-dynlist,.open-file-browser,select,input")?;
        let widget = format!("widget.cbid.firewall.{id}.{key}");
        control.set_id(&widget);
        child(&field, ".cbi-value-title")?.set_attribute("for", &widget)?;
        match key.as_str() {
            "match" | "entry" => {
                for item in data.items() {
                    add(&control, &item.raw(), false)?;
                }
            }
            "counters" => {
                set(&control, "checked", &(data.raw() == "1").into())?;
                child(&field, ".cbi-checkbox label")?.set_attribute("for", &widget)?;
            }
            "loadfile" => files::select(form, &field, &data.raw(), values.get("bytes").0.as_f64())?,
            "family" if !data.present() => (),
            _ => {
                set(&control, "value", &data.raw().into())?;
                if control.class_list().contains("cbi-input-text") {
                    form.mark(&control)?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn read(form: &Editor, panel: &Element) -> Result<Option<JsValue>, JsValue> {
    let fields = Object::new();
    let mut valid = true;
    for field in widgets::items(panel, ".cbi-value")? {
        let key = attr(&field, "data-name")?;
        let data: JsValue = match key.as_str() {
            "loadfile" => value(&child(&field, "input[type=hidden]")?)?.into(),
            "counters" => {
                if widgets::checked(&child(&field, "input")?)? {
                    "1".into()
                } else {
                    "0".into()
                }
            }
            "match" | "entry" => {
                let list = child(&field, ".cbi-dynlist")?;
                let entries = widgets::entries(&list)?;
                if key == "entry" {
                    valid &= form.mark(&child(&list, ".cbi-input-text")?)?.is_none();
                } else if entries.is_empty() {
                    valid = false;
                    let menu = child(&list, ".cbi-dropdown")?;
                    menu.class_list().add_1("cbi-input-invalid")?;
                    menu.set_attribute(
                        "data-tooltip",
                        &form
                            .tr("Expecting: %s")
                            .replace("%s", &form.tr("non-empty value")),
                    )?;
                    menu.set_attribute("data-tooltip-style", "error")?;
                }
                entries
                    .into_iter()
                    .map(JsValue::from)
                    .collect::<Array>()
                    .into()
            }
            _ => {
                let input = child(&field, "select,input")?;
                valid &= form.mark(&input)?.is_none();
                value(&input)?.into()
            }
        };
        Reflect::set(&fields, &key.into(), &data)?;
    }
    Ok(valid.then(|| fields.into()))
}

fn append(menu: &Element, key: &str) -> Result<(), JsValue> {
    let list = menu.closest(".cbi-dynlist")?.ok_or(JsValue::NULL)?;
    if !key.is_empty() && key != "-" {
        add(&list, key, true)?;
        menu.class_list().remove_1("cbi-input-invalid")?;
        menu.remove_attribute("data-tooltip")?;
        menu.remove_attribute("data-tooltip-style")?;
    }
    changes::fold(menu)
}
pub(super) fn custom(input: &Element) -> Result<(), JsValue> {
    let menu = input.closest(".cbi-dropdown")?.ok_or(JsValue::NULL)?;
    append(&menu, value(input)?.trim())?;
    set(input, "value", &"".into())
}
pub(super) fn click(form: &Editor, el: &Element) -> Result<bool, JsValue> {
    if let Some(field) = el.closest("[data-name=loadfile]")? {
        files::click(form, &field, el)?;
        return Ok(true);
    }
    let Some(list) = el.closest(".cbi-dynlist")? else {
        return Ok(false);
    };
    if el.class_list().contains("cbi-button-add") {
        form.add(&list)?;
    } else if let Some(menu) = el.closest(".cbi-dropdown")? {
        if !menu.has_attribute("open") {
            changes::open_dropdown(&menu)?;
        } else if el.closest("[unselectable]")?.is_none() {
            let key = el
                .closest("ul.dropdown > li")?
                .and_then(|li| li.get_attribute("data-value"))
                .unwrap_or_default();
            append(&menu, &key)?;
        }
    }
    Ok(true)
}
