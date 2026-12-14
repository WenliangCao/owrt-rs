//! Browser-only enhancement. The browser owns password entry, autofill,
//! submit, redirects and cookies. WASM never receives credentials.
//! Handlers live for this document; server-rendered forms work without WASM.

#![forbid(unsafe_code)]

mod changes;
mod sort;
mod status;
mod tooltip;

use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, Event, EventTarget, HtmlElement, Window};

fn listen(
    target: &EventTarget,
    name: &str,
    callback: impl FnMut(Event) + 'static,
) -> Result<(), JsValue> {
    let handler = Closure::<dyn FnMut(Event)>::new(callback);
    target.add_event_listener_with_callback(name, handler.as_ref().unchecked_ref())?;
    // The browser holds the JS callback, and can collect it with the page.
    let _ = handler.into_js_value();
    Ok(())
}

fn follow_theme(window: &Window, root: Element) -> Result<(), JsValue> {
    if root.has_attribute("data-darkmode") {
        return Ok(());
    }
    let Some(query) = window.match_media("(prefers-color-scheme: dark)")? else {
        return Ok(());
    };
    let media = query.clone();
    let update = move || {
        root.set_attribute(
            "data-darkmode",
            if media.matches() { "true" } else { "false" },
        )
    };
    update()?;
    listen(&query, "change", move |_| {
        let _ = update();
    })
}

fn login(doc: &Document) -> Result<(), JsValue> {
    let Some(form) = doc.get_element_by_id("login-form") else {
        return Ok(());
    };
    let Some(dialog) = doc.query_selector(".modal.login")? else {
        return Ok(());
    };
    let Some(spinner) = doc.get_element_by_id("login-progress") else {
        return Ok(());
    };
    listen(&form, "submit", move |_| {
        let children = dialog.children();
        for index in 0..children.length() {
            if let Some(node) = children
                .item(index)
                .and_then(|n| n.dyn_into::<HtmlElement>().ok())
                && !node.is_same_node(Some(&spinner))
            {
                let _ = node.style().set_property("display", "none");
            }
        }
        let _ = spinner.remove_attribute("hidden");
    })
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    let Some(window) = web_sys::window() else {
        return Ok(());
    };
    let Some(doc) = window.document() else {
        return Ok(());
    };
    if let Some(root) = doc.document_element() {
        follow_theme(&window, root)?;
    }
    login(&doc)?;
    changes::activate(&doc)?;
    tooltip::activate(&doc)?;
    status::activate(&window, &doc)
}
