//! LED modal fields. The shared grid owns display, ordering and submission.
use super::{
    attr, child, choices,
    dialog::set,
    value,
    widgets::{checked, items},
};
use crate::value::Value;
use js_sys::{Object, Reflect};
use wasm_bindgen::JsValue;
use web_sys::Element;

pub(super) fn dependencies(panel: &Element, update_hint: bool) -> Result<(), JsValue> {
    let trigger = child(panel, "[data-key=trigger]")?;
    let select = child(&trigger, "select")?;
    let selected = value(&select)?;
    if update_hint
        && let Some(node) = trigger.query_selector(".cbi-value-description")?
        && let Some(hint) = select
            .query_selector("option:checked")?
            .and_then(|o| o.get_attribute("data-hint"))
    {
        node.set_text_content(Some(&hint));
    }
    for field in items(panel, "[data-when]")? {
        let when = attr(&field, "data-when")?;
        field
            .class_list()
            .toggle_with_force("hidden", !when.is_empty() && when != selected)?;
    }
    Ok(())
}

pub(super) fn fill(panel: &Element, id: &str, values: &Value) -> Result<(), JsValue> {
    for field in items(panel, ".cbi-value")? {
        let name = attr(&field, "data-name")?;
        let input = values.get(&attr(&field, "data-key")?);
        let widget = format!("widget.cbid.system.{id}.{name}");
        field.set_id(&format!("cbi-system-{id}-{name}"));
        child(&field, ".cbi-value-title")?.set_attribute("for", &widget)?;
        if let Some(menu) = field.query_selector(".cbi-dropdown")? {
            menu.set_id(&format!("cbid.system.{id}.{name}"));
            choices::fill(&menu, &input)?;
        } else if let Some(select) = field.query_selector("select")? {
            select.set_id(&widget);
            if input.present() {
                let current = input.raw();
                set(&select, "value", &current.clone().into())?;
                if value(&select)? != current {
                    let option = panel
                        .owner_document()
                        .ok_or(JsValue::NULL)?
                        .create_element("option")?;
                    option.set_attribute("value", &current)?;
                    option.set_text_content(Some(&current));
                    select.append_child(&option)?;
                    set(&select, "value", &current.into())?;
                }
            }
        } else {
            let control = child(&field, "input")?;
            control.set_id(&widget);
            if control.get_attribute("type").as_deref() == Some("checkbox") {
                child(&field, ".cbi-checkbox label")?.set_attribute("for", &widget)?;
                set(&control, "checked", &(input.raw() == "1").into())?;
            } else {
                set(
                    &control,
                    "value",
                    &input.0.as_string().unwrap_or_default().into(),
                )?;
            }
        }
    }
    dependencies(panel, values.get("trigger").present())
}

pub(super) fn read(panel: &Element) -> Result<JsValue, JsValue> {
    let values = Object::new();
    for field in items(panel, ".cbi-value:not(.hidden)")? {
        let key = attr(&field, "data-key")?;
        let item = if let Some(menu) = field.query_selector(".cbi-dropdown")? {
            choices::read(&menu)?
        } else if let Some(flag) = field.query_selector("input[type=checkbox]")? {
            JsValue::from_str(if checked(&flag)? { "1" } else { "0" })
        } else {
            value(&child(&field, "input,select")?)?.into()
        };
        Reflect::set(&values, &key.into(), &item)?;
    }
    Ok(values.into())
}
