//! A single modal for a snapshot of one displayed flow. The table can be
//! refreshed or reordered while it is open. No flow is stored in Web Storage.
use super::{Table, find, listen, sort};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlDialogElement, HtmlElement, HtmlInputElement, KeyboardEvent};

fn show(dialog: &HtmlDialogElement, row: &Element) -> Result<(), JsValue> {
    let identity = row.get_attribute("data-flow").ok_or(JsValue::NULL)?;
    let mut parts = identity.splitn(4, ' ');
    let mut part = || parts.next().ok_or(JsValue::NULL);
    let (ip, from, to, protocol) = (part()?, part()?, part()?, part()?);
    let cell = |i| {
        row.children()
            .item(i)
            .and_then(|e| e.text_content())
            .unwrap_or_default()
    };
    let bytes = row
        .last_element_child()
        .and_then(|c| c.get_attribute("data-value"))
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or(JsValue::NULL)?;
    let total = format!("{}B", super::display::binary(bytes as f64));
    let packets = row.get_attribute("data-packets").ok_or(JsValue::NULL)?;
    let title = cell(3);
    let subtitle = format!("{} · {protocol}", cell(2));
    for (selector, text) in [
        ("#flow-title", title.as_str()),
        ("#flow-subtitle", &subtitle),
        ("#flow-source", from),
        ("#flow-destination", to),
        ("#flow-total", &total),
        ("#flow-packets", &packets),
    ] {
        find(dialog, selector)?.set_text_content(Some(text));
    }
    dialog.set_attribute("data-ip", ip)?;
    dialog.set_attribute("data-return", &identity)?;
    dialog.show_modal()
}

pub(super) fn restore(view: &Element, target: Option<Element>) -> Result<(), JsValue> {
    let el = match target {
        Some(row) => row,
        None => find(view, "#filter-connections")?,
    };
    el.dyn_into::<HtmlElement>()?.focus()
}

pub(super) fn announce_sort(headers: &Element) -> Result<(), JsValue> {
    for i in 0..headers.children().length() {
        let th = headers.children().item(i).ok_or(JsValue::NULL)?;
        match th.get_attribute("data-sort-direction").as_deref() {
            Some("asc") => th.set_attribute("aria-sort", "ascending")?,
            Some("desc") => th.set_attribute("aria-sort", "descending")?,
            _ => th.remove_attribute("aria-sort")?,
        }
    }
    Ok(())
}

pub(super) fn attach(table: &Rc<Table>) -> Result<(), JsValue> {
    let dialog: HtmlDialogElement = find(&table.view, "#flow-detail")?.dyn_into()?;
    for name in ["click", "keydown"] {
        let panel = dialog.clone();
        let headers = table.headers.clone();
        listen(&table.body, name, move |event| {
            if let Some(key) = event.dyn_ref::<KeyboardEvent>() {
                if key.repeat()
                    || key.is_composing()
                    || !matches!(key.key().as_str(), "Enter" | " ")
                {
                    return;
                }
                event.prevent_default();
            }
            let Some(el) = event.target().and_then(|e| e.dyn_into::<Element>().ok()) else {
                return;
            };
            if el.has_attribute("data-sortable-row") {
                let _ = sort::clicked(&el).and_then(|()| announce_sort(&headers));
            } else if let Ok(Some(row)) = el.closest("tr[data-flow]") {
                let _ = show(&panel, &row);
            }
        })?;
    }
    let body = table.body.clone();
    let view = table.view.clone();
    let panel = dialog.clone();
    listen(&dialog, "close", move |_| {
        let Some(id) = panel.get_attribute("data-return") else {
            return;
        };
        let rows = body.children();
        let target = (0..rows.length())
            .filter_map(|i| rows.item(i))
            .find(|e| e.get_attribute("data-flow").as_ref() == Some(&id));
        let _ = restore(&view, target);
    })?;
    let panel = dialog.clone();
    let state = table.clone();
    let input: HtmlInputElement = find(&table.view, "#filter-connections")?.dyn_into()?;
    listen(&dialog, "click", move |event| {
        let Some(el) = event.target().and_then(|e| e.dyn_into::<Element>().ok()) else {
            return;
        };
        if el.has_attribute("data-search")
            && let Some(ip) = panel.get_attribute("data-ip")
        {
            input.set_value(&ip);
            *state.filter.borrow_mut() = ip;
            let _ = panel.remove_attribute("data-return");
            panel.close();
            let _ = input.focus();
        } else if el.closest("[data-close]").ok().flatten().is_some() {
            panel.close();
        }
    })
}
