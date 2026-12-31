//! The browser owns login, autofill, redirects and cookies. The separate
//! password editor uses JS string handles and the browser's form encoder;
//! the complete passwords are never converted to Rust strings here.

#![forbid(unsafe_code)]

#[path = "../../src/amount.rs"]
mod amount;
mod attended;
mod changes;
mod channel;
#[path = "../../src/system/check.rs"]
mod check;
mod dashboard;
mod diagnostics;
mod firewall;
mod flash;
mod graph;
#[path = "../../src/html.rs"]
mod html;
#[path = "../../src/page/icons.rs"]
mod icons;
mod identity;
#[path = "../../src/key.rs"]
mod key;
mod logs;
mod notice;
mod processes;
mod reboot;
mod repokeys;
mod services;
mod software;
mod sort;
mod sshkeys;
mod status;
mod system;
mod tabs;
mod theme;
mod tooltip;
mod transfer;
mod value;

use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Event, EventTarget, HtmlElement, XmlHttpRequest};

fn post(
    path: &str,
    body: &str,
    timeout: u32,
    done: impl FnOnce(u16, String) + 'static,
) -> Result<(), JsValue> {
    post_as(
        path,
        "application/x-www-form-urlencoded",
        body,
        timeout,
        done,
    )
}

fn post_as(
    path: &str,
    content_type: &str,
    body: &str,
    timeout: u32,
    done: impl FnOnce(u16, String) + 'static,
) -> Result<(), JsValue> {
    request(path, timeout, done, |xhr| {
        xhr.set_request_header("Content-Type", content_type)?;
        xhr.send_with_opt_str(Some(body))
    })
}

fn request(
    path: &str,
    timeout: u32,
    done: impl FnOnce(u16, String) + 'static,
    send: impl FnOnce(&XmlHttpRequest) -> Result<(), JsValue>,
) -> Result<(), JsValue> {
    let xhr = XmlHttpRequest::new()?;
    xhr.open("POST", path)?;
    xhr.set_timeout(timeout);
    let request = xhr.clone();
    let end = Closure::<dyn FnMut(Event)>::once(move |_| {
        done(
            request.status().unwrap_or_default(),
            request.response_text().ok().flatten().unwrap_or_default(),
        );
    });
    xhr.set_onloadend(Some(end.as_ref().unchecked_ref()));
    send(&xhr)?;
    let _ = end.into_js_value();
    Ok(())
}

fn read_text(
    file: &web_sys::File,
    done: impl FnOnce(Option<String>) + 'static,
) -> Result<(), JsValue> {
    let reader = web_sys::FileReader::new()?;
    let end = Closure::<dyn FnMut(Event)>::once(move |e: Event| {
        done(
            e.target()
                .and_then(|o| o.dyn_into::<web_sys::FileReader>().ok())
                .and_then(|r| r.result().ok())
                .and_then(|v| v.as_string()),
        );
    });
    reader.set_onloadend(Some(end.as_ref().unchecked_ref()));
    reader.read_as_text(file)?;
    let _ = end.into_js_value();
    Ok(())
}

fn listen(
    target: &EventTarget,
    name: &str,
    callback: impl Fn(Event) + 'static,
) -> Result<(), JsValue> {
    // Modal Browse clicks synchronously dispatch another click on the hidden input.
    let handler = Closure::<dyn Fn(Event)>::new(callback);
    target.add_event_listener_with_callback(name, handler.as_ref().unchecked_ref())?;
    // The browser holds the JS callback, and can collect it with the page.
    let _ = handler.into_js_value();
    Ok(())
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
    if let (Some(toggle), Some(password)) = (
        doc.get_element_by_id("show-password"),
        doc.get_element_by_id("luci_password"),
    ) {
        let button = toggle.clone();
        listen(&toggle, "click", move |_| {
            let show = password.get_attribute("type").as_deref() == Some("password");
            let kind = if show { "text" } else { "password" };
            if password.set_attribute("type", kind).is_ok() {
                let _ = button.set_attribute("aria-pressed", if show { "true" } else { "false" });
            }
        })?;
        toggle.remove_attribute("hidden")?;
    }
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
    login(&doc)?;
    let _ = theme::install(&window, &doc);
    let _ = dashboard::install(&window, &doc);
    identity::activate(&doc)?;
    changes::activate(&doc)?;
    tooltip::activate(&doc)?;
    processes::activate(&doc)?;
    services::activate(&window, &doc)?;
    system::sections(&doc)?;
    sshkeys::activate(&doc)?;
    repokeys::activate(&doc)?;
    reboot::activate(&doc)?;
    flash::activate(&window, &doc)?;
    software::activate(&doc)?;
    attended::activate(&doc)?;
    diagnostics::activate(&doc)?;
    firewall::activate(&doc)?;
    if let Some(route) = doc.query_selector("[data-routing],#view[data-routes]")? {
        tabs::attach(&window, route)?;
    }
    status::activate(&window, &doc)
}
