//! Local inspection of a single authorized routing snapshot. Keep the same
//! rows for sorting, switching IP families and opening the raw JSON entry.
use crate::listen;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlDialogElement, HtmlElement, HtmlInputElement};

fn filter(view: &Element, field: &HtmlInputElement) -> Result<(), JsValue> {
    let query = field.value().trim().to_lowercase();
    let panels = view.query_selector_all(".gw-panel")?;
    for i in 0..panels.length() {
        let panel = panels.item(i).ok_or(JsValue::NULL)?.dyn_into::<Element>()?;
        let rows = panel.query_selector_all("tr:not(.table-titles,.placeholder)")?;
        let mut visible = 0;
        for j in 0..rows.length() {
            let row = rows
                .item(j)
                .ok_or(JsValue::NULL)?
                .dyn_into::<HtmlElement>()?;
            let cells = row.children();
            let hit = query.is_empty()
                || (0..cells.length()).any(|column| {
                    cells
                        .item(column)
                        .and_then(|cell| cell.text_content())
                        .is_some_and(|value| value.to_lowercase().contains(&query))
                });
            if row.hidden() == hit {
                row.set_hidden(!hit);
            }
            visible += u32::from(hit);
        }
        let total = rows.length();
        let label = if query.is_empty() || total == 0 {
            total.to_string()
        } else {
            format!("{visible} / {total}")
        };
        panel
            .query_selector("[role=status]")?
            .ok_or(JsValue::NULL)?
            .set_text_content(Some(&label));
        if let Some(empty) = panel.query_selector(":scope > p")? {
            empty.dyn_into::<HtmlElement>()?.set_hidden(visible != 0);
        }
    }
    Ok(())
}

pub(super) fn attach(view: &Element) -> Result<(), JsValue> {
    let field = view
        .query_selector("#route-filter")?
        .ok_or(JsValue::NULL)?
        .dyn_into::<HtmlInputElement>()?;
    filter(view, &field)?;
    let list = view.clone();
    let input = field.clone();
    listen(&field, "input", move |_| {
        let _ = filter(&list, &input);
    })?;
    let Some(panel) = view.query_selector("#route-detail")? else {
        return Ok(());
    };
    let detail = panel.query_selector("pre")?.ok_or(JsValue::NULL)?;
    let dialog = panel.dyn_into::<HtmlDialogElement>()?;
    listen(view, "click", move |event| {
        if let Some(button) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
            && button
                .matches("button[aria-haspopup=dialog]")
                .unwrap_or(false)
            && let Some(raw) = button.get_attribute("data-tooltip")
        {
            detail.set_text_content(Some(&raw));
            detail.set_scroll_top(0);
            let _ = dialog.show_modal();
        }
    })
}
