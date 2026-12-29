//! GridSection changes the session order only on save. Record operations
//! on adjacent visible rows, never invent a complete package order in JS.
use super::{attr, child, target, widgets::items};
use crate::{listen, sort};
use js_sys::{Array, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, Event, HtmlElement, Window};

pub(super) fn measure(table: &Element) -> Result<(), JsValue> {
    let mut max = 0;
    for actions in items(table, "td.cbi-section-actions > div")? {
        max = max.max(actions.unchecked_ref::<HtmlElement>().offset_width());
    }
    if max > 0 {
        let size = format!("{max}px");
        for cell in items(table, ".cbi-section-actions")? {
            let style = cell.unchecked_ref::<HtmlElement>().style();
            style.set_property("min-width", &size)?;
            style.set_property("width", &size)?;
        }
    }
    Ok(())
}

fn record(moves: &Array, from: &Element, to: &Element, after: bool) -> Result<(), JsValue> {
    if moves.length() == 0
        && let Some(view) = from.closest("#view")?
        && let Some(note) = view.query_selector("[data-order-note]")?
    {
        note.remove_attribute("hidden")?;
    }
    let from = attr(from, "data-sid")?;
    let to = attr(to, "data-sid")?;
    moves.push(&Array::of3(&from.into(), &to.into(), &after.into()));
    Ok(())
}

pub(super) fn sort_by(header: &Element, moves: &Array) -> Result<(), JsValue> {
    let Some(table) = header.closest("table")? else {
        return Ok(());
    };
    let index = attr(header, "data-name")?;
    let reverse = header.get_attribute("data-sort-direction").as_deref() == Some("desc");
    for h in items(&table, "th[data-sort-direction]")? {
        h.remove_attribute("data-sort-direction")?;
    }
    for cell in items(&table, "td.flash")? {
        cell.class_list().remove_1("flash")?;
    }
    let body = child(&table, "tbody")?;
    let mut records = Vec::new();
    for row in items(&body, "tr[data-sid]")? {
        let cell = child(&row, &format!("td[data-name={index}]"))?;
        let key = if let Some(raw) = cell.get_attribute("data-raw") {
            raw
        } else if cell.query_selector("em")?.is_some() {
            "null".to_owned()
        } else {
            cell.text_content().unwrap_or_default()
        };
        records.push((JsValue::from_str(&sort::key(key.trim())), row, cell));
    }
    let compare = sort::numeric_order()?;
    records.sort_by(|a, b| {
        if reverse {
            compare(&b.0, &a.0)
        } else {
            compare(&a.0, &b.0)
        }
    });
    let mut previous = None;
    for (_, row, cell) in records {
        cell.class_list().add_1("flash")?;
        body.append_child(&row)?;
        if let Some(last) = previous {
            record(moves, &row, &last, true)?;
        }
        previous = Some(row);
    }
    header.set_attribute("data-sort-direction", if reverse { "asc" } else { "desc" })
}

fn coordinate(event: &Event) -> Result<f64, JsValue> {
    let e = if event.type_() == "touchmove" {
        let touches = Reflect::get(event, &"touches".into())?;
        Reflect::get(&touches, &0.into())?
    } else {
        event.clone().into()
    };
    Reflect::get(&e, &"clientY".into())?
        .as_f64()
        .ok_or(JsValue::NULL)
}

fn background(window: &Window, row: &Element) -> Result<(String, &'static str), JsValue> {
    let mut node = Some(row.clone());
    while let Some(el) = node {
        node = el.parent_element();
        let Some(style) = window.get_computed_style(&el)? else {
            continue;
        };
        let rgb = style.get_property_value("background-color")?;
        if let Some(value) = rgb.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
            let mut parts = value
                .split(',')
                .map(|c| c.trim().parse::<u32>().unwrap_or(0));
            if let (Some(r), Some(g), Some(b)) = (parts.next(), parts.next(), parts.next()) {
                let shadow = if 299 * r + 587 * g + 114 * b > 186000 {
                    "black"
                } else {
                    "white"
                };
                return Ok((format!("rgba({value},0.8)"), shadow));
            }
        }
    }
    Ok(("rgba(255,255,255,0.8)".into(), "black"))
}

fn touch_preview(row: &Element, y: f64) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let doc = row.owner_document().ok_or(JsValue::NULL)?;
    let ghost = if let Some(el) = doc.query_selector(".touchsort-element")? {
        el
    } else {
        let el = doc.create_element("div")?;
        el.set_class_name("touchsort-element");
        el.set_attribute("aria-hidden", "true")?;
        let bounds = row.get_bounding_client_rect();
        let handle = child(row, ".drag-handle")?;
        let grip = handle.get_bounding_client_rect();
        let (bg, fg) = background(&window, row)?;
        el.set_attribute("style",&format!("position:absolute;pointer-events:none;box-shadow:0 0 3px {fg};background:{bg};left:{}px;width:{}px;height:{}px",bounds.left(),bounds.width(),grip.height()+4.))?;
        let copy = handle.clone_node_with_deep(true)?.dyn_into::<Element>()?;
        copy.set_attribute(
            "style",
            &format!(
                "position:absolute;top:2px;left:{}px;width:{}px",
                grip.left() - bounds.left(),
                grip.width()
            ),
        )?;
        el.append_child(&copy)?;
        doc.body().ok_or(JsValue::NULL)?.append_child(&el)?;
        row.class_list().remove_1("flash")?;
        handle.unchecked_ref::<HtmlElement>().blur()?;
        el
    };
    let top = window.scroll_y()? + y - ghost.get_bounding_client_rect().height() / 2.;
    ghost
        .unchecked_ref::<HtmlElement>()
        .style()
        .set_property("top", &format!("{top}px"))?;
    let height = window.inner_height()?.as_f64().ok_or(JsValue::NULL)?;
    if y < 30. || y > height - 30. {
        window.scroll_by_with_x_and_y(0., if y < 30. { -30. } else { 30. });
    }
    Ok(())
}

fn drag(body: &Element, moves: &Array, event: &Event) -> Result<(), JsValue> {
    let kind = event.type_();
    if matches!(kind.as_str(), "dragstart" | "touchstart") {
        let Some(el) = target(event) else {
            return Ok(());
        };
        if el.closest(".drag-handle")?.is_some()
            && let Some(row) = el.closest("tr[data-sid]")?
        {
            row.class_list().add_1("dragging")?;
        }
        return Ok(());
    }
    let Some(row) = body.query_selector("tr.dragging")? else {
        return Ok(());
    };
    if matches!(kind.as_str(), "touchend" | "touchcancel")
        && let Some(doc) = row.owner_document()
        && let Some(ghost) = doc.query_selector(".touchsort-element")?
    {
        ghost.remove();
    }
    let selected = body.query_selector("tr.drag-over-below, tr.drag-over-above")?;
    let after = selected
        .as_ref()
        .is_some_and(|r| r.class_list().contains("drag-over-below"));
    if let Some(el) = &selected {
        el.class_list()
            .remove_2("drag-over-below", "drag-over-above")?;
    }
    match kind.as_str() {
        "dragover" | "touchmove" => {
            event.prevent_default();
            let y = coordinate(event)?;
            let touch = kind == "touchmove";
            if touch {
                touch_preview(&row, y)?;
            }
            for other in items(body, "tr[data-sid]:not(.dragging)")? {
                let bounds = other.get_bounding_client_rect();
                if (y >= bounds.top() || touch && other.previous_element_sibling().is_none())
                    && (y <= bounds.bottom() || touch && other.next_element_sibling().is_none())
                {
                    let below = y > bounds.top() + bounds.height() / 2.;
                    other.class_list().add_1(if below {
                        "drag-over-below"
                    } else {
                        "drag-over-above"
                    })?;
                    break;
                }
            }
        }
        "drop" | "touchend" => {
            if let Some(dest) = selected {
                event.prevent_default();
                let next = if after {
                    dest.next_element_sibling()
                } else {
                    Some(dest.clone())
                };
                body.insert_before(&row, next.as_ref().map(|v| v.as_ref()))?;
                record(moves, &row, &dest, after)?;
                if kind == "touchend" {
                    row.class_list().add_1("flash")?;
                }
            }
            row.class_list().remove_1("dragging")?;
        }
        _ => row.class_list().remove_1("dragging")?,
    }
    Ok(())
}

pub(super) fn prepare(table: &Element, writable: bool) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let touch = Reflect::has(&window, &"ontouchstart".into())?;
    for handle in items(table, ".drag-handle")? {
        handle.set_attribute(
            "draggable",
            if writable && !touch { "true" } else { "false" },
        )?;
        if touch {
            handle
                .unchecked_ref::<HtmlElement>()
                .style()
                .set_property("touch-action", "none")?;
        }
    }
    measure(table)
}

pub(super) fn attach(table: Element, moves: &Array, writable: bool) -> Result<(), JsValue> {
    prepare(&table, writable)?;
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    if writable {
        let body = child(&table, "tbody")?;
        for name in [
            "dragstart",
            "dragover",
            "drop",
            "dragend",
            "touchstart",
            "touchmove",
            "touchend",
            "touchcancel",
        ] {
            let list = body.clone();
            let moves = moves.clone();
            listen(&body, name, move |event| {
                let _ = drag(&list, &moves, &event);
            })?;
        }
    }
    listen(&window, "resize", move |_| {
        let _ = measure(&table);
    })
}
