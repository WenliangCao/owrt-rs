//! Custom values, network devices and ordered multi-select fields. The hidden preview
//! added while a dropdown is open never contributes a second selection.
use super::{attr, child, dialog::set, value, widgets::items};
use crate::{changes, value::Value};
use js_sys::Array;
use wasm_bindgen::JsValue;
use web_sys::Element;

fn entries(menu: &Element) -> Result<Vec<Element>, JsValue> {
    items(menu, ":scope > ul:not(.preview) > li:not([unselectable])")
}

fn insert_device(menu: &Element, id: &str, missing: bool) -> Result<(), JsValue> {
    let doc = menu.owner_document().ok_or(JsValue::NULL)?;
    let node = doc.create_element("li")?;
    node.set_attribute("data-value", id)?;
    if menu.has_attribute("data-absent") {
        let image = doc.create_element("img")?;
        let label = attr(
            menu,
            if missing {
                "data-absent"
            } else {
                "data-custom"
            },
        )?;
        let description = format!("{label}: \"{id}\"");
        image.set_attribute("title", if missing { &label } else { &description })?;
        image.set_attribute("src", "/luci-static/resources/icons/ethernet_disabled.svg")?;
        node.append_child(&image)?;
        for (class, text) in [("hide-open", id), ("hide-close", description.as_str())] {
            let span = doc.create_element("span")?;
            span.set_class_name(class);
            span.set_text_content(Some(text));
            node.append_child(&span)?;
        }
    } else {
        node.set_text_content(Some(id));
    }
    let list = child(menu, "ul:not(.preview)")?;
    let custom = list.query_selector("li[unselectable]")?;
    list.insert_before(&node, custom.as_deref())?;
    Ok(())
}

fn select(menu: &Element, values: &[String], missing: bool) -> Result<(), JsValue> {
    let multi = menu.has_attribute("multiple");
    if !multi
        && let [id] = values
        && !id.is_empty()
        && !entries(menu)?
            .iter()
            .any(|el| el.get_attribute("data-value").as_ref() == Some(id))
    {
        insert_device(menu, id, missing)?;
    }
    let mut chosen = Vec::new();
    for entry in entries(menu)? {
        let key = entry.get_attribute("data-value").unwrap_or_default();
        let selected = values.contains(&key);
        if selected {
            entry.set_attribute("selected", "")?;
            if chosen.len() < 3 {
                entry.set_attribute("display", &chosen.len().to_string())?;
            } else {
                entry.remove_attribute("display")?;
            }
            chosen.push(key);
        } else {
            entry.remove_attribute("selected")?;
            entry.remove_attribute("display")?;
        }
        if multi {
            set(&child(&entry, "input")?, "checked", &selected.into())?;
        }
    }
    if chosen.is_empty() {
        menu.set_attribute("empty", "")?;
    } else {
        menu.remove_attribute("empty")?;
    }
    if chosen.len() > 3 {
        menu.set_attribute("more", "")?;
    } else {
        menu.remove_attribute("more")?;
    }
    if let Some(preview) = menu.query_selector("ul.preview")? {
        preview.set_text_content(None);
        for entry in items(menu, "ul.dropdown li[display]")? {
            preview.append_child(&entry.clone_node_with_deep(true)?)?;
        }
    }
    let raw = chosen.join(" ");
    set(menu, "value", &raw.clone().into())?;
    child(menu, ":scope > div > input")?.set_attribute("value", &raw)
}

pub(super) fn fill(menu: &Element, field: &Value) -> Result<(), JsValue> {
    let values = if field.is_list() {
        field.items().map(|v| v.raw()).collect::<Vec<_>>()
    } else if menu.has_attribute("multiple") {
        field.raw().split_whitespace().map(str::to_owned).collect()
    } else {
        vec![field.raw()]
    };
    select(menu, &values, true)
}

pub(super) fn read(menu: &Element) -> Result<JsValue, JsValue> {
    if !menu.has_attribute("multiple") {
        return Ok(value(menu)?.into());
    }
    let values = Array::new();
    for entry in entries(menu)? {
        if entry.has_attribute("selected") {
            values.push(&attr(&entry, "data-value")?.into());
        }
    }
    Ok(values.into())
}

pub(super) fn create(menu: &Element, input: &Element) -> Result<(), JsValue> {
    let id = value(input)?;
    let id = id.trim();
    if !id.is_empty() && id != "-" {
        select(menu, &[id.to_owned()], false)?;
        set(input, "value", &"".into())?;
    }
    changes::fold(menu)
}

pub(super) fn click(menu: &Element, node: &Element) -> Result<(), JsValue> {
    if !menu.has_attribute("open") {
        return changes::open_dropdown(menu);
    }
    if node.closest("li[unselectable]")?.is_some() {
        return Ok(());
    }
    if let Some(entry) = node.closest("ul.dropdown > li")? {
        let key = entry.get_attribute("data-value").unwrap_or_default();
        if menu.has_attribute("multiple") {
            let mut chosen = Vec::new();
            for option in entries(menu)? {
                if option.has_attribute("selected") != option.is_same_node(Some(&entry)) {
                    chosen.push(attr(&option, "data-value")?);
                }
            }
            return select(menu, &chosen, false);
        }
        select(menu, &[key], false)?;
    }
    changes::fold(menu)
}
