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
    let holder = if menu.has_attribute("multiple") {
        node.set_inner_html(r#"<form><input type="checkbox" tabindex="-1"></form><label></label>"#);
        child(&node, "label")?
    } else {
        node.clone()
    };
    if let Some(create) = menu.get_attribute("data-new-network") {
        let badge = doc.create_element("span")?;
        badge.set_class_name("ifacebadge");
        badge.set_attribute("style","background:repeating-linear-gradient(45deg,rgba(204,204,204,0.5),rgba(204,204,204,0.5) 5px,rgba(255,255,255,0.5) 5px,rgba(255,255,255,0.5) 10px)")?;
        badge.set_text_content(Some(&format!("{id}: ")));
        let note = doc.create_element("em")?;
        note.set_text_content(Some(&format!("({create})")));
        badge.append_child(&note)?;
        holder.append_child(&badge)?;
    } else if menu.has_attribute("data-absent") {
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
        holder.append_child(&image)?;
        for (class, text) in [("hide-open", id), ("hide-close", description.as_str())] {
            let span = doc.create_element("span")?;
            span.set_class_name(class);
            span.set_text_content(Some(text));
            holder.append_child(&span)?;
        }
    } else {
        holder.set_text_content(Some(id));
    }
    let list = child(menu, "ul:not(.preview)")?;
    let custom = list.query_selector("li[unselectable]")?;
    list.insert_before(&node, custom.as_deref())?;
    Ok(())
}

fn select(menu: &Element, values: &[String], missing: bool) -> Result<(), JsValue> {
    let multi = menu.has_attribute("multiple");
    // A non-creatable zone picker falls back to its first visible entry
    // when an explicitly configured zone is no longer available.
    let fallback;
    let values = if !multi
        && menu.has_attribute("data-bounded")
        && !entries(menu)?
            .iter()
            .any(|e| values.contains(&e.get_attribute("data-value").unwrap_or_default()))
    {
        fallback = [entries(menu)?
            .first()
            .and_then(|e| e.get_attribute("data-value"))
            .unwrap_or_default()];
        &fallback[..]
    } else {
        values
    };
    let protocol = menu.has_attribute("data-protocol");
    let display = menu
        .get_attribute("data-display")
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(3);
    if protocol {
        for id in values {
            if entries(menu)?
                .iter()
                .any(|e| e.get_attribute("data-value").as_ref() == Some(id))
            {
                continue;
            }
            let label = crate::check::fw::protocol(id).map_or(id.as_str(), |(_, name)| name);
            let doc = menu.owner_document().ok_or(JsValue::NULL)?;
            let node = doc.create_element("li")?;
            node.set_attribute("data-value", id)?;
            node.set_inner_html(
                r#"<form><input type="checkbox" tabindex="-1"></form><label></label>"#,
            );
            child(&node, "label")?.set_text_content(Some(label));
            let list = child(menu, "ul")?;
            let custom = list.query_selector("li[unselectable]")?;
            list.insert_before(&node, custom.as_deref())?;
        }
    }
    if multi
        && (menu.has_attribute("data-absent")
            || menu.has_attribute("data-free-text")
            || (!missing && menu.has_attribute("data-new-network")))
    {
        for id in values {
            if !id.is_empty()
                && !entries(menu)?
                    .iter()
                    .any(|e| e.get_attribute("data-value").as_ref() == Some(id))
            {
                insert_device(menu, id, missing)?;
            }
        }
    } else if !multi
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
            if chosen.len() < display {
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
            let checkbox = child(&entry, "input")?;
            set(&checkbox, "checked", &selected.into())?;
            if !menu.has_attribute("optional") {
                set(
                    &checkbox,
                    "disabled",
                    &(selected && values.len() == 1).into(),
                )?;
            }
        }
    }
    // A required picker can be bounded (e.g. relay addresses).
    // In that case there is no custom entry, even for an empty list.
    if menu.has_attribute("data-mandatory")
        && let Some(custom) = menu.query_selector("li[unselectable]")?
    {
        if chosen.is_empty() {
            custom.set_attribute("selected", "")?;
            custom.set_attribute("display", "0")?;
        } else {
            custom.remove_attribute("selected")?;
            custom.remove_attribute("display")?;
        }
    }
    if chosen.is_empty() && !menu.has_attribute("data-mandatory") {
        menu.set_attribute("empty", "")?;
    } else {
        menu.remove_attribute("empty")?;
    }
    if chosen.len() > display {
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
    if let Some(placeholder) = menu.get_attribute("data-empty") {
        let more = child(menu, ".more")?;
        more.set_text_content(None);
        if chosen.is_empty() && menu.has_attribute("data-plain") {
            more.set_text_content(Some(&placeholder));
        } else if chosen.is_empty() {
            let em = menu
                .owner_document()
                .ok_or(JsValue::NULL)?
                .create_element("em")?;
            em.set_text_content(Some(&placeholder));
            more.append_child(&em)?;
        } else {
            more.set_text_content(Some("···"));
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

fn selected(menu: &Element) -> Result<Vec<String>, JsValue> {
    entries(menu)?
        .iter()
        .filter(|e| e.has_attribute("selected"))
        .map(|e| attr(e, "data-value"))
        .collect()
}

pub(super) fn create(menu: &Element, input: &Element) -> Result<(), JsValue> {
    let id = value(input)?;
    let id = id.trim();
    if !id.is_empty() && id != "-" {
        let values = if menu.has_attribute("data-protocol") {
            let mut ids = selected(menu)?;
            ids.retain(|v| v != "all");
            for raw in id.split_whitespace() {
                let name = crate::check::fw::protocol(raw).map_or(raw, |(name, _)| name);
                ids.push(name.to_owned());
            }
            if ids.iter().any(|v| v == "all") {
                ids = vec!["all".into()];
            }
            ids
        } else if menu.has_attribute("multiple") {
            let mut ids = selected(menu)?;
            ids.push(id.to_owned());
            ids
        } else {
            vec![id.to_owned()]
        };
        select(menu, &values, false)?;
        set(input, "value", &"".into())?;
    }
    changes::fold(menu)
}

pub(super) fn click(menu: &Element, node: &Element) -> Result<(), JsValue> {
    if !menu.has_attribute("open") {
        if node.matches("input")? {
            return Ok(());
        }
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
            if menu.has_attribute("data-protocol") {
                if key == "all" {
                    chosen = vec![key]
                } else {
                    chosen.retain(|v| v != "all");
                    if chosen.is_empty() {
                        chosen.push(key);
                    }
                }
            }
            return select(menu, &chosen, false);
        }
        select(menu, &[key], false)?;
    }
    changes::fold(menu)
}

// Hydrate a CGI-rendered form without treating list pickers as fields.
pub(super) fn initialize(panel: &Element) -> Result<(), JsValue> {
    for menu in items(panel, ".cbi-dropdown")? {
        if menu.closest(".cbi-dynlist")?.is_some() {
            continue;
        }
        let initial = if menu.has_attribute("multiple") {
            read(&menu)?
        } else {
            value(&child(&menu, ":scope > div > input[type=hidden]")?)?.into()
        };
        fill(&menu, &Value(initial))?;
    }
    Ok(())
}
