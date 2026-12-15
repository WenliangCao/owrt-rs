//! The link poll only owns port badges. All form fields remain local
//! until the native planner returns an authenticated session readback.
use super::{
    Action, Editor, Poll, Value, attr, changes, child, grid, listen, poll_text, status, target,
    value,
    widgets::{checked, items},
};
use crate::{
    check::switch::FormId,
    notice::{self, Kind},
};
use js_sys::{Array, JSON, Object, Reflect, encode_uri_component};
use std::collections::BTreeMap;
use std::rc::Rc;
use wasm_bindgen::JsValue;
use web_sys::{DomParser, Element, SupportedType, Window};

fn pack(view: &Element) -> Result<Object, JsValue> {
    let entries = Array::new();
    for row in items(view, "[data-section-id]")? {
        let fields = Object::new();
        for cell in items(&row, "[data-name]:not(.hidden)")? {
            let input = child(&cell, "input,select")?;
            let key = if input.has_attribute("data-vid") {
                "vid".to_owned()
            } else {
                attr(&cell, "data-name")?
            };
            let text = if input.get_attribute("type").as_deref() == Some("checkbox") {
                u8::from(checked(&input)?).to_string()
            } else {
                value(&input)?
            };
            Reflect::set(&fields, &key.into(), &text.into())?;
        }
        let id = attr(&row, "data-section-id")?;
        entries.push(&Array::of2(&id.into(), &fields));
    }
    Object::from_entries(&entries)
}

fn mirror(view: &Element) -> Result<(), JsValue> {
    for row in items(view, "[data-switch-options]")? {
        let show = row
            .query_selector(
                "[data-name=enable_mirror_rx] :checked,[data-name=enable_mirror_tx] :checked",
            )?
            .is_some();
        for control in items(&row, "[data-mirror]")? {
            control.class_list().toggle_with_force("hidden", !show)?;
        }
    }
    Ok(())
}

fn validate(page: &Editor, remove: Option<&str>) -> Result<Option<String>, JsValue> {
    let mut first = None;
    for table in items(&page.view, "table")? {
        let low = attr(&table, "data-min")?;
        let high = attr(&table, "data-max")?;
        let number = |raw: &str| raw.parse::<u16>().map_err(|_| JsValue::NULL);
        let bounds = (number(&low)?, number(&high)?);
        let mut ids = BTreeMap::new();
        let mut untagged = BTreeMap::new();
        let mut cells = Vec::new();
        for row in items(&table, "tr[data-sid]")? {
            if row.get_attribute("data-sid").as_deref() == remove {
                continue;
            }
            for el in items(&row, "input[data-vid],select")? {
                let cell = el.closest("td")?.ok_or(JsValue::NULL)?;
                let raw = value(&el)?;
                let id = FormId::parse(&raw, bounds);
                let key = attr(&cell, "data-name")?;
                let vid = el.has_attribute("data-vid");
                if vid {
                    if let Some(id) = id {
                        *ids.entry(id).or_insert(0_u32) += 1;
                    }
                } else if raw == "u" {
                    *untagged.entry(key.clone()).or_insert(0_u32) += 1;
                }
                cells.push((el, attr(&cell, "data-title")?, key, raw, vid, id));
            }
        }
        for (el, title, key, raw, vid, id) in cells {
            let reason = if vid && id.is_none() {
                let expected = if raw.is_empty() {
                    page.tr("non-empty value")
                } else {
                    page.tr("value between %f and %f")
                        .replacen("%f", &low, 1)
                        .replacen("%f", &high, 1)
                };
                Some(page.tr("Expecting: %s").replace("%s", &expected))
            } else if vid && id.is_some_and(|id| ids[&id] > 1) {
                Some(page.tr("Invalid VLAN ID given! Only unique IDs are allowed"))
            } else if !vid && raw == "u" && untagged[&key] > 1 {
                Some(
                    page.tr("%s is untagged in multiple VLANs!")
                        .replace("%s", &title),
                )
            } else {
                None
            };
            el.class_list()
                .toggle_with_force("cbi-input-invalid", reason.is_some())?;
            if let Some(reason) = reason {
                el.set_attribute("data-tooltip", &reason)?;
                el.set_attribute("data-tooltip-style", "error")?;
                if first.is_none() {
                    let prefix = page
                        .tr("Option \"%s\" contains an invalid input value.")
                        .replace("%s", &title);
                    first = Some(format!("{prefix} {reason}"));
                }
            } else {
                el.remove_attribute("data-tooltip")?;
                el.remove_attribute("data-tooltip-style")?;
            }
        }
    }
    Ok(first)
}

// Building the first VLAN row changes each break in the port title
// to an individual newline text node. The boundaries affect table widths.
// Empty tables and poll responses keep their line breaks.
fn initialize(view: &Element) -> Result<(), JsValue> {
    for table in items(view, "table")? {
        if table.query_selector("tr[data-sid]")?.is_some() {
            for br in items(&table, "small[data-switch] br")? {
                br.replace_with_with_str_1("\n")?;
            }
        }
    }
    measure(view)
}

fn measure(view: &Element) -> Result<(), JsValue> {
    for table in items(view, "table")? {
        grid::measure(&table)?;
    }
    Ok(())
}

fn refresh(view: &Element, reply: &str) -> Result<(), JsValue> {
    let doc = DomParser::new()?.parse_from_string(reply, SupportedType::TextHtml)?;
    let fresh = doc
        .query_selector("#view[data-switches]")?
        .ok_or(JsValue::NULL)?;
    if attr(&fresh, "data-token")? != attr(view, "data-token")?
        || child(&fresh, ".cbi-button-save")?.has_attribute("disabled")
    {
        return Err(JsValue::NULL);
    }
    changes::install_parsed_review(&doc)?;
    let before = attr(&fresh, "data-before")?;
    view.set_text_content(None);
    while let Some(node) = fresh.first_child() {
        view.append_child(&node)?;
    }
    view.set_attribute("data-before", &before)?;
    for item in items(view, "[data-migration]")? {
        notice::show(view, &value(&item)?, Kind::Plain)?;
        item.remove();
    }
    initialize(view)
}

pub(super) fn submit(
    page: &Editor,
    button: &Element,
    apply: Option<Action>,
) -> Result<(), JsValue> {
    let remove = button.get_attribute("data-remove");
    if let Some(problem) = validate(page, remove.as_deref())? {
        return page.error(&problem);
    }
    let action = if let Some(id) = remove {
        Array::of2(&"remove".into(), &id.into())
    } else if let Some(id) = button.get_attribute("data-add") {
        Array::of2(&"add".into(), &id.into())
    } else {
        Array::of1(&"save".into())
    };
    let form = pack(&page.view)?;
    let command = String::from(encode_uri_component(&String::from(JSON::stringify(
        &Array::of2(&action, &form),
    )?)));
    let before = attr(&page.view, "data-before")?;
    let view = page.view.clone();
    page.request(
        button,
        &format!("before={before}&command={command}"),
        move |reply| {
            if apply.is_none() && refresh(&view, &reply).is_ok() {
                return Ok(());
            }
            changes::saved(&reply, apply)
        },
    )
}

fn update_links(view: &Element, payload: &str) -> Result<(), JsValue> {
    let states = Value(JSON::parse(payload)?);
    for badge in items(view, "small[data-switch][data-port]")? {
        let ports = states.get(&attr(&badge, "data-switch")?);
        let label = ports.get(&attr(&badge, "data-port")?);
        if let Some(html) = label.0.as_string() {
            // The same server formatter writes the initial markup and
            // escapes every translated string. Port names are lookup keys.
            badge.set_inner_html(&html);
        }
    }
    Ok(())
}

pub(crate) fn attach(
    window: &Window,
    view: &Element,
    refresh: Element,
    poll: Rc<Poll>,
) -> Result<(), JsValue> {
    let main = view.closest("#maincontent")?.ok_or(JsValue::NULL)?;
    notice::attach(&main)?;
    for item in items(view, "[data-unknown]")? {
        notice::show(view, &value(&item)?, Kind::Text)?;
        item.remove();
    }
    initialize(view)?;
    let table = view.clone();
    listen(window, "resize", move |_| {
        let _ = measure(&table);
    })?;
    let page = Rc::new(Editor::new(view)?);
    let form = page.clone();
    listen(view, "click", move |e| {
        if let Some(el) = target(&e) {
            let _ = form.click(&el);
        }
    })?;
    for event in ["change", "focusout", "keyup"] {
        let form = page.clone();
        listen(view, event, move |e| {
            if let Some(el) = target(&e) {
                if el.get_attribute("type").as_deref() == Some("checkbox") {
                    let _ = mirror(&form.view);
                } else if matches!(el.tag_name().as_str(), "INPUT" | "SELECT") {
                    let _ = validate(&form, None);
                }
            }
        })?;
    }
    let url = format!("{}?ports=1", window.location().pathname()?);
    status::install(window, refresh, poll.clone(), 5000, move || {
        if page.view.has_attribute("data-pending") {
            return;
        }
        let current = page.view.clone();
        let _ = poll_text(&poll, &page.view, &url, move |body| {
            let _ = update_links(&current, &body);
        });
    })
}
