//! Document-wide, text-only tooltip. Event delegation keeps the target valid
//! when polling replaces lease rows and the underlying buttons are detached.

use crate::listen;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, Event, HtmlElement};

fn show(tip: &HtmlElement, target: &Element) -> Result<(), JsValue> {
    let Some(text) = target.get_attribute("data-tooltip") else {
        return Ok(());
    };
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let rect = target.get_bounding_client_rect();
    tip.set_class_name("cbi-tooltip");
    if let Some(style) = target.get_attribute("data-tooltip-style") {
        tip.class_list().add_1(&style)?;
    }
    tip.set_text_content(Some(&format!("▲ {text}")));
    let height = f64::from(tip.offset_height());
    let opens_below = target
        .query_selector(":scope > ul.dropdown[style]:first-child")?
        .and_then(|list| list.dyn_into::<HtmlElement>().ok())
        .is_some_and(|list| {
            list.style()
                .get_property_value("top")
                .is_ok_and(|top| !top.is_empty())
        });
    let above =
        opens_below || rect.bottom() + height > window.inner_height()?.as_f64().unwrap_or_default();
    let y = if above {
        tip.set_text_content(Some(&format!("▼ {text}")));
        rect.top() - height
    } else {
        rect.bottom()
    };
    tip.style()
        .set_property("left", &format!("{}px", rect.left() + window.scroll_x()?))?;
    tip.style()
        .set_property("top", &format!("{}px", y + window.scroll_y()?))?;
    // A transient validation message must never obscure a clickable button.
    tip.style().set_property("pointer-events", "none")?;
    tip.style().set_property("opacity", "1")
}

fn target(event: &Event) -> Option<Element> {
    event
        .target()?
        .dyn_into::<Element>()
        .ok()?
        .closest("[data-tooltip]")
        .ok()?
}

pub(super) fn activate(doc: &Document) -> Result<(), JsValue> {
    let Some(body) = doc.body() else {
        return Ok(());
    };
    if doc.get_element_by_id("view").is_none() || doc.get_element_by_id("login-form").is_some() {
        return Ok(());
    }
    let tip = doc.create_element("div")?.dyn_into::<HtmlElement>()?;
    tip.set_class_name("cbi-tooltip");
    body.append_child(&tip)?;
    for name in ["mouseover", "focusin"] {
        let tip = tip.clone();
        listen(doc, name, move |e| {
            if let Some(button) = target(&e) {
                let _ = show(&tip, &button);
            }
        })?;
    }
    for name in ["mouseout", "focusout"] {
        let tip = tip.clone();
        listen(doc, name, move |_| {
            // Validation may already have removed data-tooltip on input.
            if tip.has_attribute("style") {
                let _ = tip.style().set_property("opacity", "0");
            }
        })?;
    }
    if doc
        .query_selector("#view[data-zones],#view[data-dns]")?
        .is_some()
    {
        // A validation result can change while focus remains on the
        // text input. Reposition the existing tooltip; don't steal focus.
        let current = tip.clone();
        listen(doc, "keyup", move |event| {
            if let Some(input) = event.target().and_then(|v| v.dyn_into::<Element>().ok())
                && input.class_list().contains("cbi-input-text")
                && input.matches(":focus").unwrap_or(false)
            {
                if input.has_attribute("data-tooltip") {
                    let _ = show(&current, &input);
                } else if current.has_attribute("style") {
                    let _ = current.style().set_property("opacity", "0");
                }
            }
        })?;
    }
    let done = tip.clone();
    listen(&tip, "transitionend", move |_| {
        if done.style().get_property_value("opacity").as_deref() == Ok("0") {
            let _ = done.remove_attribute("style");
        }
    })
}
