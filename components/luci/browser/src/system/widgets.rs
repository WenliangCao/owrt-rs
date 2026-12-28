//! Bootstrap choice menus, dependent NTP controls and a reorderable list.
//! Every listener is delegated to the view or the list, not to a row which
//! may be removed and re-added many times in a long session.
use super::{Editor, attr, child, target, value};
use crate::{changes, check, listen, value::Value};
use js_sys::{Array, Object, Reflect};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, Event, HtmlElement, KeyboardEvent};

pub(super) fn checked(e: &Element) -> Result<bool, JsValue> {
    Ok(Reflect::get(e, &"checked".into())?.is_truthy())
}
pub(super) fn items(el: &Element, selector: &str) -> Result<Vec<Element>, JsValue> {
    let nodes = el.query_selector_all(selector)?;
    (0..nodes.length())
        .map(|n| {
            nodes
                .item(n)
                .ok_or(JsValue::NULL)?
                .dyn_into::<Element>()
                .map_err(Into::into)
        })
        .collect()
}
pub(super) fn names(list: &Element) -> Result<Vec<String>, JsValue> {
    items(list, ".item > input[type=hidden]")?
        .iter()
        .map(value)
        .collect()
}
pub(super) fn entries(list: &Element) -> Result<Vec<String>, JsValue> {
    let mut entries = names(list)?;
    let pending = value(&child(list, ".add-item input")?)?;
    if list.closest("[data-kind=rule]")?.is_some() {
        for raw in pending.split_ascii_whitespace() {
            if !entries.iter().any(|v| v == raw) {
                entries.push(raw.to_owned());
            }
        }
    } else if !pending.trim().is_empty() && !entries.contains(&pending) {
        entries.push(pending);
    }
    Ok(entries)
}
pub(super) fn field_value(field: &Element) -> Result<JsValue, JsValue> {
    if let Some(list) = field.query_selector(".cbi-dynlist")? {
        return Ok(entries(&list)?
            .into_iter()
            .map(JsValue::from)
            .collect::<Array>()
            .into());
    }
    let input = child(field, "input, select, textarea")?;
    if input.get_attribute("type").as_deref() == Some("checkbox") {
        return Ok(if checked(&input)? { "1" } else { "0" }.into());
    }
    Ok(value(&input)?.into())
}

fn dependencies(view: &Element) -> Result<(), JsValue> {
    if view.has_attribute("data-sections") {
        for row in items(view, "[data-section-id]")? {
            let Some(toggle) = row.query_selector("[data-name=_direct] input")? else {
                continue;
            };
            let direct = checked(&toggle)?;
            for (name, hidden) in [("DirectInterface", !direct), ("Interface", direct)] {
                child(&row, &format!("[data-name={name}]"))?
                    .class_list()
                    .toggle_with_force("hidden", hidden)?;
            }
        }
        return Ok(());
    }
    let Some(toggle) = view.query_selector("[data-name=enabled] input")? else {
        return Ok(());
    };
    let on = checked(&toggle)?;
    let server = on && checked(&child(view, "[data-name=enable_server] input")?)?;
    for (field, visible) in [
        ("enable_server", on),
        ("interface", server),
        ("use_dhcp", on),
        ("server", on),
    ] {
        child(view, &format!("[data-name={field}]"))?
            .class_list()
            .toggle_with_force("hidden", !visible)?;
    }
    Ok(())
}

fn fields(row: &Element) -> Result<JsValue, JsValue> {
    let data = Object::new();
    if let Some(id) = row.get_attribute("data-section-id") {
        Reflect::set(&data, &"id".into(), &id.into())?;
    }
    for field in items(row, ".cbi-value[data-name]")? {
        let name = attr(&field, "data-name")?;
        if name != "_systime" {
            Reflect::set(&data, &name.into(), &field_value(&field)?)?;
        }
    }
    Ok(data.into())
}

impl Editor {
    pub(super) fn values(&self) -> Result<Value, JsValue> {
        if self.view.has_attribute("data-sections") {
            let rows = Array::new();
            for row in items(&self.view, ".cbi-section-node[data-section-id]")? {
                rows.push(&fields(&row)?);
            }
            return Ok(Value(rows.into()));
        }
        Ok(Value(fields(&self.view)?))
    }

    pub(super) fn mark(&self, input: &Element) -> Result<Option<String>, JsValue> {
        let Some(field) = input.closest(".cbi-value[data-name],[data-inline] td[data-name]")?
        else {
            return Ok(None);
        };
        if field.class_list().contains("hidden") {
            return Ok(None);
        }
        let name = attr(&field, "data-name")?;
        let raw = value(input)?;
        let dhcp = self.view.has_attribute("data-dhcp");
        let issue = if dhcp || self.view.has_attribute("data-dns") {
            let group = field.closest("[data-kind]")?.ok_or(JsValue::NULL)?;
            let required = input.closest("[data-required]")?.is_some();
            let empty = match field.query_selector(".cbi-dynlist")? {
                Some(list) => names(&list)?.is_empty(),
                None => true,
            };
            if dhcp && name == "server_addr" {
                let row = field.closest("tr")?.ok_or(JsValue::NULL)?;
                let origin = value(&child(&row, "[data-name=local_addr] .cbi-dropdown")?)?;
                check::dhcp::relay(&origin, &raw)
            } else if required && raw.is_empty() && empty {
                Some("non-empty value")
            } else if dhcp {
                check::dhcp::invalid(&attr(&group, "data-kind")?, &name, &raw)
            } else {
                check::dns::invalid(&attr(&group, "data-kind")?, &name, &raw)
            }
        } else if self.view.has_attribute("data-zones") {
            check::fw::zone_problem(&name, &raw)
        } else if self.view.has_attribute("data-policy") {
            if name == "src_mac" && input.closest("[data-kind=rule]")?.is_some() {
                check::fw::rule_mac_error(&raw)
            } else if name == "src_mac" {
                check::fw::mac_error(&raw)
            } else {
                check::fw::ip_error(&raw)
            }
        } else if self.view.has_attribute("data-routes") {
            let dialog = field.closest("[data-kind]")?.ok_or(JsValue::NULL)?;
            check::routing::invalid(&name, attr(&dialog, "data-kind")?.ends_with('6'), &raw)
        } else if self.view.has_attribute("data-ipsets") {
            check::ipset::invalid(&name, &raw)
        } else {
            check::invalid(&name, &raw)
        };
        if let Some(problem) = issue {
            let mut expected = self.tr(problem);
            if matches!(name.as_str(), "subnet" | "masq_src" | "masq_dest")
                && self.view.has_attribute("data-zones")
                || name == "src_mac" && input.closest("[data-kind=rule]")?.is_none()
                || self.view.has_attribute("data-policy")
                    && matches!(name.as_str(), "src_ip" | "dest_ip")
            {
                expected = self
                    .tr("Potential negation of: %s")
                    .replace("%s", &expected);
            }
            if let Some((lo, hi)) = check::routing::limits(&name) {
                expected =
                    expected
                        .replacen("%f", &lo.to_string(), 1)
                        .replacen("%f", &hi.to_string(), 1);
            }
            if problem == "One of the following: %s" {
                let alternatives: &[&str] = if self.view.has_attribute("data-zones") {
                    &[
                        "valid UCI identifier",
                        "valid hostname",
                        "valid network in address/netmask notation",
                    ]
                } else {
                    &["valid IP address or prefix", "valid MAC address"]
                };
                let lines = alternatives
                    .iter()
                    .map(|name| format!("\n - {}", self.tr(name)))
                    .collect::<String>();
                expected = expected.replace("%s", &lines);
            }
            let reason = if problem == "Invalid set name"
                || dhcp
                    && matches!(name.as_str(), "server_addr" | "mac" | "tag" | "networkid")
                    && problem != "non-empty value"
            {
                expected
            } else {
                self.tr("Expecting: %s").replace("%s", &expected)
            };
            input.class_list().add_1("cbi-input-invalid")?;
            input.set_attribute("data-tooltip", &reason)?;
            input.set_attribute("data-tooltip-style", "error")?;
            let title = field
                .get_attribute("data-title")
                .or_else(|| {
                    field
                        .query_selector(".cbi-value-title")
                        .ok()
                        .flatten()?
                        .text_content()
                })
                .unwrap_or_default();
            let hint = self
                .tr("Option \"%s\" contains an invalid input value.")
                .replace("%s", &title);
            return Ok(Some(format!("{hint} {reason}")));
        }
        input.class_list().remove_1("cbi-input-invalid")?;
        input.remove_attribute("data-tooltip")?;
        input.remove_attribute("data-tooltip-style")?;
        Ok(None)
    }

    pub(super) fn validate(&self, remove: Option<&str>) -> Result<Option<String>, JsValue> {
        let fields = if self.view.has_attribute("data-dhcp") {
            ".cbi-input-text,[data-inline] td > [data-field] > .cbi-dropdown"
        } else {
            ".cbi-input-text"
        };
        for input in items(&self.view, fields)? {
            if let Some(id) = remove
                && input
                    .closest("[data-section-id]")?
                    .and_then(|e| e.get_attribute("data-section-id"))
                    .as_deref()
                    == Some(id)
            {
                continue;
            }
            if let Some(message) = self.mark(&input)? {
                return Ok(Some(message));
            }
        }
        Ok(None)
    }
    pub(super) fn add(&self, list: &Element) -> Result<(), JsValue> {
        let slot = child(list, ".add-item")?;
        let input = child(&slot, "input")?;
        let text = value(&input)?;
        if text.is_empty() || list.has_attribute("disabled") || self.mark(&input)?.is_some() {
            return Ok(());
        }
        if list.closest("[data-kind=rule]")?.is_some() {
            for part in text.split_ascii_whitespace() {
                append_choice(list, part, true)?;
            }
        } else if !names(list)?.contains(&text) {
            append(list, &text, &text, true)?;
        }
        Reflect::set(&input, &"value".into(), &"".into())?;
        Ok(())
    }
}

pub(super) fn append(list: &Element, text: &str, label: &str, flash: bool) -> Result<(), JsValue> {
    let slot = child(list, ".add-item")?;
    let doc = list.owner_document().ok_or(JsValue::NULL)?;
    let row = doc.create_element("div")?;
    row.set_class_name(if flash { "item flash" } else { "item" });
    row.set_attribute("tabindex", "0")?;
    row.set_attribute("draggable", "true")?;
    let span = doc.create_element("span")?;
    span.set_text_content(Some(label));
    let field = doc.create_element("input")?;
    field.set_attribute("type", "hidden")?;
    field.set_attribute("value", text)?;
    row.append_child(&span)?;
    row.append_child(&field)?;
    list.insert_before(&row, Some(&slot))?;
    Ok(())
}
fn select_network(menu: &Element, entry: &Element) -> Result<(), JsValue> {
    if let Some(old) = menu.query_selector("li[selected]")? {
        old.remove_attribute("selected")?;
        old.remove_attribute("display")?;
    }
    entry.set_attribute("selected", "")?;
    entry.set_attribute("display", "0")?;
    let value = attr(entry, "data-value")?;
    child(menu, "input")?.set_attribute("value", &value)?;
    Reflect::set(menu, &"value".into(), &value.into())?;
    Ok(())
}

// LuCI resets the map, not the whole page. Keep scroll, the selected
// apply mode and the session journal. Hidden menu inputs have no browser
// defaultValue separate from their current value, unlike text and flags.
pub(super) fn reset_sections(view: &Element) -> Result<(), JsValue> {
    for input in items(view, ".cbi-map input:not([type=hidden])")? {
        let (name, initial) = if input.get_attribute("type").as_deref() == Some("checkbox") {
            ("checked", "defaultChecked")
        } else {
            ("value", "defaultValue")
        };
        Reflect::set(
            &input,
            &name.into(),
            &Reflect::get(&input, &initial.into())?,
        )?;
        input.class_list().remove_1("cbi-input-invalid")?;
        input.remove_attribute("data-tooltip")?;
        input.remove_attribute("data-tooltip-style")?;
    }
    for menu in items(view, ".cbi-map .cbi-dropdown")? {
        let initial = attr(&menu, "data-initial")?;
        for choice in items(&menu, "li[data-value]")? {
            if attr(&choice, "data-value")? == initial {
                select_network(&menu, &choice)?;
                break;
            }
        }
        menu.class_list().remove_1("focus")?;
    }
    dependencies(view)
}

pub(super) fn network(menu: &Element, el: &Element) -> Result<(), JsValue> {
    if !menu.has_attribute("open") {
        return changes::open_dropdown(menu);
    }
    let selection = el.closest("ul.dropdown li[data-value]")?;
    changes::fold(menu)?;
    if let Some(entry) = selection {
        select_network(menu, &entry)?;
        menu.class_list().add_1("focus")?;
    }
    Ok(())
}

// The delete affordance is the ::after hit area. Clicking text in a
// candidate must never drop it from a subsequent save.
fn remove_click(event: &Event, item: &Element) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let Some(style) = window.get_computed_style_with_pseudo_elt(item, "::after")? else {
        return Ok(());
    };
    let size = style
        .get_property_value("width")?
        .trim_end_matches("px")
        .parse::<f64>()
        .unwrap_or_default();
    let x = Reflect::get(event, &"clientX".into())?
        .as_f64()
        .unwrap_or_default();
    if size > 0. && item.get_bounding_client_rect().right() - x <= size {
        item.remove();
    }
    Ok(())
}

fn focus(item: Option<Element>) {
    if let Some(node) = item.and_then(|el| el.dyn_into::<HtmlElement>().ok()) {
        let _ = node.focus();
    }
}

pub(super) fn keyboard(editor: &Editor, ev: &KeyboardEvent, el: &Element) -> Result<(), JsValue> {
    if let Some(drop) = el.closest(".cbi-dropdown")? {
        let open = drop.has_attribute("open");
        match ev.key().as_str() {
            "Escape" if open => changes::fold(&drop)?,
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" if !open => {
                changes::open_dropdown(&drop)?;
            }
            "ArrowUp" | "ArrowDown" if open => {
                let next = if ev.key() == "ArrowUp" {
                    el.previous_element_sibling()
                } else {
                    el.next_element_sibling()
                };
                let Some(next) = next.filter(|el| el.has_attribute("data-value")) else {
                    return Ok(());
                };
                if next.has_attribute("unselectable")
                    && drop.closest("[data-vlans],[data-global],[data-dhcp],[data-dns],[aria-labelledby=instance-title]")?.is_some()
                {
                    focus(next.query_selector(".create-item-input")?);
                    ev.prevent_default();
                    return Ok(());
                }
                // Arrow movement carries the highlight. Moving focus with
                // Tab does not change it or commit a value.
                changes::highlight(&drop, &next)?;
            }
            "Enter" | " " if open => editor.click(el)?,
            _ => return Ok(()),
        }
        ev.prevent_default();
    } else if let Some(list) = el.closest(".cbi-dynlist")? {
        if let Some(item) = el.closest(".item")? {
            match ev.key().as_str() {
                "Backspace" => focus(item.previous_element_sibling()),
                "Delete" => focus(item.next_element_sibling().map(|n| {
                    if n.class_list().contains("add-item") {
                        n.first_element_child().unwrap_or(n)
                    } else {
                        n
                    }
                })),
                _ => return Ok(()),
            }
            item.remove();
            ev.prevent_default();
        } else if ev.key() == "Enter" {
            if !(editor.view.has_attribute("data-zones")
                || editor.view.has_attribute("data-dns")
                || editor.view.has_attribute("data-dhcp"))
                || !el.class_list().contains("cbi-input-invalid")
            {
                editor.add(&list)?;
            }
            ev.prevent_default();
        }
    }
    Ok(())
}

fn drag(list: &Element, event: &Event) -> Result<(), JsValue> {
    let Some(el) = target(event) else {
        return Ok(());
    };
    match event.type_().as_str() {
        "dragstart" | "touchstart" => {
            if let Some(row) = el.closest(".item")? {
                row.class_list().add_1("dragging")?;
            }
        }
        "dragover" => event.prevent_default(),
        "dragenter" => el.class_list().add_1("drag-over")?,
        "dragleave" => el.class_list().remove_1("drag-over")?,
        "touchmove" => {
            if let Some(row) = list.query_selector(".dragging")? {
                let touches = Reflect::get(event, &"touches".into())?;
                let point = Reflect::get(&touches, &0.into())?;
                let y = Reflect::get(&point, &"clientY".into())?
                    .as_f64()
                    .ok_or(JsValue::NULL)?;
                for other in items(list, ".item:not(.dragging)")? {
                    let rect = other.get_bounding_client_rect();
                    if y > rect.top() && y < rect.bottom() {
                        let next = if y < (rect.top() + rect.bottom()) / 2. {
                            Some(other)
                        } else {
                            other.next_element_sibling()
                        };
                        list.insert_before(&row, next.as_ref().map(|e| e.as_ref()))?;
                        break;
                    }
                }
                event.prevent_default();
            }
        }
        "drop" => {
            event.prevent_default();
            el.class_list().remove_1("drag-over")?;
            if let Some(row) = list.query_selector(".dragging")? {
                let to = el.closest(".item")?.unwrap_or(child(list, ".add-item")?);
                list.insert_before(&row, Some(&to))?;
            }
        }
        "dragend" | "touchend" | "touchcancel" => {
            if let Some(row) = list.query_selector(".dragging")? {
                row.class_list().remove_1("dragging")?;
            }
        }
        _ => {}
    }
    Ok(())
}

// Restore nodes rather than reparsing user-supplied list text as HTML.
// Keep the live list itself: all its event handlers are delegated there.
fn restore_list(list: &Element, saved: &web_sys::Node) -> Result<(), JsValue> {
    let source = saved.clone_node_with_deep(true)?;
    list.set_text_content(None);
    while let Some(item) = source.first_child() {
        list.append_child(&item)?;
    }
    Ok(())
}

pub(super) fn attach(editor: &Rc<Editor>) -> Result<(), JsValue> {
    let view = &editor.view;
    for menu in items(view, ".cbi-dropdown")? {
        let selected = value(&child(&menu, "input")?)?;
        if view.has_attribute("data-sections") {
            menu.set_attribute("data-initial", &selected)?;
        }
        Reflect::set(&menu, &"value".into(), &selected.into())?;
    }
    for name in ["keyup", "focusout"] {
        let page = editor.clone();
        listen(view, name, move |ev| {
            if let Some(el) = target(&ev)
                && el.class_list().contains("cbi-input-text")
            {
                let _ = page.mark(&el);
            }
        })?;
    }
    let root = view.clone();
    listen(view, "change", move |_| {
        let _ = dependencies(&root);
    })?;
    let page = editor.clone();
    listen(view, "keydown", move |ev| {
        if let Some(key) = ev.dyn_ref::<KeyboardEvent>()
            && let Some(el) = target(&ev)
            && matches!(el.closest("[disabled]"), Ok(None))
        {
            let _ = keyboard(&page, key, &el);
        }
    })?;
    for list in items(view, ".cbi-dynlist:not([disabled])")? {
        if view.has_attribute("data-sections") {
            let reset = child(view, ".cbi-button-reset")?;
            let restore = list.clone();
            let initial = list.clone_node_with_deep(true)?;
            listen(&reset, "click", move |_| {
                if matches!(restore.closest("[data-pending]"), Ok(None)) {
                    let _ = restore_list(&restore, &initial);
                }
            })?;
        }
    }
    lists(view)
}
pub(super) fn lists(view: &Element) -> Result<(), JsValue> {
    // Some lists (e.g. the ASU package selection) arrive after the map
    // has been attached. Bind once, and scope each event to its live list.
    listen(view, "click", move |e| {
        if let Some(el) = target(&e)
            && let Ok(Some(item)) = el.closest(".cbi-dynlist:not([disabled]) .item")
        {
            let _ = remove_click(&e, &item);
        }
    })?;
    for name in [
        "dragstart",
        "dragover",
        "dragenter",
        "dragleave",
        "drop",
        "dragend",
        "touchstart",
        "touchmove",
        "touchend",
        "touchcancel",
    ] {
        listen(view, name, move |ev| {
            if let Some(el) = target(&ev)
                && let Ok(Some(list)) = el.closest(".cbi-dynlist:not([disabled])")
            {
                let _ = drag(&list, &ev);
            }
        })?;
    }
    Ok(())
}

// A list option may carry a friendly label, but only its value reaches UCI.
pub(super) fn append_choice(list: &Element, key: &str, flash: bool) -> Result<(), JsValue> {
    if flash && names(list)?.iter().any(|k| k == key) {
        return Ok(());
    }
    let label = items(list, ".cbi-dropdown li[data-value]")?
        .into_iter()
        .find(|e| e.get_attribute("data-value").as_deref() == Some(key))
        .and_then(|e| e.text_content());
    append(list, key, label.as_deref().unwrap_or(key), flash)
}

fn choose_value(menu: &Element, key: &str) -> Result<(), JsValue> {
    let list = menu.closest(".cbi-dynlist")?.ok_or(JsValue::NULL)?;
    if !key.is_empty() && key != "-" {
        if list.closest("[data-kind=rule]")?.is_some() {
            for part in key.split_ascii_whitespace() {
                append_choice(&list, part, true)?;
            }
        } else {
            append_choice(&list, key, true)?;
        }
        menu.class_list().remove_1("cbi-input-invalid")?;
        menu.remove_attribute("data-tooltip")?;
        menu.remove_attribute("data-tooltip-style")?;
    }
    changes::fold(menu)
}
pub(super) fn custom_choice(input: &Element) -> Result<(), JsValue> {
    let menu = input.closest(".cbi-dropdown")?.ok_or(JsValue::NULL)?;
    choose_value(&menu, value(input)?.trim())?;
    super::dialog::set(input, "value", &"".into())
}
pub(super) fn click_list(form: &Editor, el: &Element) -> Result<bool, JsValue> {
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
            choose_value(&menu, &key)?;
        }
    }
    Ok(true)
}

// Bootstrap shows counts on inactive tabs. A badge is presentation only:
// it must never make hidden controls part of the submitted policy.
pub(super) fn sync_errors(form: &Editor, panel: &Element) -> Result<(), JsValue> {
    for pane in items(panel, "div[data-tab-title]")? {
        let name = attr(&pane, "data-tab")?;
        // The same tab keys can recur under multiple instances.
        let Some(menu) = pane
            .parent_element()
            .and_then(|p| p.previous_element_sibling())
        else {
            continue;
        };
        let Some(tab) = menu.query_selector(&format!("li[data-tab='{name}']"))? else {
            continue;
        };
        let count = pane.query_selector_all(".cbi-input-invalid")?.length();
        if count == 0 {
            tab.remove_attribute("data-errors")?;
            tab.remove_attribute("data-tooltip")?;
            tab.remove_attribute("data-tooltip-style")?;
        } else {
            let value = count.to_string();
            tab.set_attribute("data-errors", &value)?;
            tab.set_attribute(
                "data-tooltip",
                &form.tr("%d invalid field(s)").replace("%d", &value),
            )?;
            tab.set_attribute("data-tooltip-style", "error")?;
        }
    }
    Ok(())
}
