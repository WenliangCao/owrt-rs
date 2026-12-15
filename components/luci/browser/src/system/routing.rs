//! Route modals have no Disable field. The table commits its own
//! checkboxes only on a grid action, not while saving a modal.
use super::{
    Editor, attr, child, choices,
    dialog::{inline, set},
    value,
    widgets::{checked, items},
};
use crate::value::Value;
use js_sys::{Array, Object};
use wasm_bindgen::JsValue;
use web_sys::Element;

pub(super) fn fill(
    form: &Editor,
    panel: &Element,
    id: &str,
    values: &Value,
) -> Result<(), JsValue> {
    for field in items(panel, ".cbi-value")? {
        let key = attr(&field, "data-name")?;
        let input = values.get(&key);
        let raw = input.raw();
        let control = child(&field, ".cbi-dropdown,select,input")?;
        let widget = format!("widget.cbid.network.{id}.{key}");
        if control.class_list().contains("cbi-dropdown") {
            choices::fill(&control, &input)?;
        } else if control.matches("input[type=checkbox]")? {
            set(&control, "checked", &(raw == "1").into())?;
            child(&field, ".cbi-checkbox label")?.set_attribute("for", &widget)?;
        } else {
            // Preserve an installed extension's route type on an unrelated
            // edit. It isn't an available choice on a new row.
            if control.matches("select")?
                && !raw.is_empty()
                && !items(&control, "option")?
                    .iter()
                    .any(|o| value(o).ok().as_ref() == Some(&raw))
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
        control.set_id(&widget);
        if control.class_list().contains("cbi-input-text") {
            form.mark(&control)?;
        }
        child(&field, ".cbi-value-title")?.set_attribute("for", &widget)?;
    }
    Ok(())
}

pub(super) fn read(form: &Editor, panel: &Element) -> Result<Option<JsValue>, JsValue> {
    let fields = Object::new();
    let mut valid = true;
    for field in items(panel, ".cbi-value")? {
        let key = attr(&field, "data-name")?;
        let control = child(&field, ".cbi-dropdown,select,input")?;
        let val = if control.matches("input[type=checkbox]")? {
            if checked(&control)? {
                "1".to_owned()
            } else {
                "0".to_owned()
            }
        } else {
            valid &= form.mark(&control)?.is_none();
            value(&control)?
        };
        js_sys::Reflect::set(&fields, &key.into(), &val.into())?;
    }
    Ok(valid.then(|| fields.into()))
}

pub(super) fn pack(view: &Element, moves: &Array, cmd: &Array) -> Result<Array, JsValue> {
    let flags = match cmd.get(0).as_string().as_deref() {
        Some("edit" | "add") => JsValue::NULL,
        _ => inline(view)?,
    };
    Ok(Array::of3(moves, &flags, cmd))
}
