//! Table actions are one-shot POSTs. A missing reply never retries a signal.
use crate::{listen, post, sort};
use js_sys::{Array, JSON};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, Event, HtmlTemplateElement};

fn target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn notice(view: &Element, code: u16) -> Result<(), JsValue> {
    let key = match code {
        403 => "data-denied",
        504 => "data-timeout",
        _ => "data-error",
    };
    crate::notice::show(
        view,
        &view.get_attribute(key).unwrap_or_default(),
        crate::notice::Kind::Plain,
    )
}

fn node(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?.ok_or(JsValue::NULL)
}

fn template(view: &Element, name: &str) -> Result<Element, JsValue> {
    node(view, name)?
        .dyn_into::<HtmlTemplateElement>()?
        .content()
        .first_element_child()
        .ok_or(JsValue::NULL)
}

fn update(view: &Element, data: &str) -> Result<(), JsValue> {
    let values = JSON::parse(data)?.dyn_into::<Array>()?;
    let doc = view.owner_document().ok_or(JsValue::NULL)?;
    let fragment = doc.create_document_fragment();
    let pattern = template(view, "#process-row")?;
    for (index, row) in values.iter().enumerate() {
        let cells = row.dyn_into::<Array>()?;
        if cells.length() != 5 {
            return Err(JsValue::NULL);
        }
        let line = pattern.clone_node_with_deep(true)?.dyn_into::<Element>()?;
        line.class_list().add_1(if index % 2 == 0 {
            "cbi-rowstyle-1"
        } else {
            "cbi-rowstyle-2"
        })?;
        let children = line.children();
        for col in 0..5 {
            let value = cells.get(col).as_string().ok_or(JsValue::NULL)?;
            if col == 0 {
                line.set_attribute("data-pid", &value)?;
            }
            let cell = children.item(col).ok_or(JsValue::NULL)?;
            cell.first_element_child()
                .unwrap_or(cell)
                .set_text_content(Some(&value));
        }
        fragment.append_child(&line)?;
    }
    if values.length() == 0 {
        fragment.append_child(&template(view, "#process-empty")?.clone_node_with_deep(true)?)?;
    }
    let header = node(view, "#processes .table-titles")?;
    for i in 0..5 {
        let cell = header.children().item(i).ok_or(JsValue::NULL)?;
        if values.length() > 0 {
            cell.set_attribute("data-sortable-row", "true")?;
        } else {
            cell.remove_attribute("data-sortable-row")?;
            cell.remove_attribute("data-sort-direction")?;
        }
    }
    let body = header.parent_element().ok_or(JsValue::NULL)?;
    while let Some(row) = header.next_element_sibling() {
        row.remove();
    }
    body.append_child(&fragment)?;
    sort::restore(view)
}

fn submit(view: &Element, button: &Element) -> Result<(), JsValue> {
    let Some(row) = button.closest("[data-pid]")? else {
        return Ok(());
    };
    let token = view
        .get_attribute("data-process-token")
        .ok_or(JsValue::NULL)?;
    let pid = row.get_attribute("data-pid").ok_or(JsValue::NULL)?;
    let signal = button.get_attribute("data-signal").ok_or(JsValue::NULL)?;
    let body = format!("token={token}&pid={pid}&signal={signal}");
    let list = view.clone();
    let control = button.clone();
    post(
        "/cgi-bin/luci/admin/status/processes",
        &body,
        30000,
        move |code, html| {
            let _ = list.remove_attribute("aria-busy");
            let _ = control.remove_attribute("disabled");
            let _ = control.class_list().remove_1("spinning");
            if code != 200 || update(&list, &html).is_err() {
                let _ = notice(&list, code);
            }
        },
    )?;
    view.set_attribute("aria-busy", "true")?;
    button.set_attribute("disabled", "")?;
    button.class_list().add_1("spinning")
}

pub(super) fn activate(doc: &Document) -> Result<(), JsValue> {
    let Some(view) = doc.query_selector("[data-process-token]")? else {
        return Ok(());
    };
    let initial = node(&view, "#process-data")?;
    update(&view, &initial.text_content().ok_or(JsValue::NULL)?)?;
    initial.remove();
    let main = doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?;
    crate::notice::attach(&main)?;
    listen(&main, "click", move |event| {
        let Some(node) = target(&event) else { return };
        if let Ok(Some(header)) = node.closest("#processes th[data-sortable-row]") {
            let _ = sort::clicked(&header);
        } else if node.has_attribute("data-signal")
            && !view.has_attribute("aria-busy")
            && submit(&view, &node).is_err()
        {
            let _ = notice(&view, 0);
        }
    })
}
