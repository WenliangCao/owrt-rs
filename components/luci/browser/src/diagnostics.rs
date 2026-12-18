//! The family selector changes the next action; only a click on the
//! closed primary button starts a request. One output owns one request.
use crate::{
    changes, listen,
    notice::{self, Kind},
    request,
};
use js_sys::encode_uri_component;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlElement, HtmlInputElement, KeyboardEvent, XmlHttpRequest};

type Result<T = ()> = std::result::Result<T, JsValue>;

fn attr(node: &Element, name: &str) -> Result<String> {
    node.get_attribute(name).ok_or(JsValue::NULL)
}

fn busy(view: &Element, button: &Element, on: bool) -> Result {
    let controls = view.query_selector_all(".diag-action > .cbi-button")?;
    for i in 0..controls.length() {
        let el = controls
            .item(i)
            .ok_or(JsValue::NULL)?
            .dyn_into::<Element>()?;
        if on {
            el.set_attribute("disabled", "true")?;
        } else {
            el.remove_attribute("disabled")?;
        }
    }
    if on {
        button.class_list().add_1("spinning")?;
        button.dyn_ref::<HtmlElement>().ok_or(JsValue::NULL)?.blur()
    } else {
        button.class_list().remove_1("spinning")
    }
}

fn run(view: &Element, button: Element, tool: &str) -> Result {
    let input = button
        .closest("td")?
        .ok_or(JsValue::NULL)?
        .query_selector("input[type=text]")?
        .ok_or(JsValue::NULL)?
        .dyn_into::<HtmlInputElement>()?;
    let out = view.query_selector("textarea")?.ok_or(JsValue::NULL)?;
    let done = out.clone();
    let page = view.clone();
    let trigger = button.clone();
    let body = format!(
        "token={}&tool={}&address={}",
        attr(view, "data-token")?,
        encode_uri_component(tool),
        encode_uri_component(&input.value())
    );
    busy(view, &button, true)?;
    let sent = request(
        "/cgi-bin/luci/admin/network/diagnostics",
        0,
        move |code, text| {
            let _ = busy(&page, &trigger, false);
            if code == 200 {
                done.set_text_content(Some(&text));
            } else {
                let message = match code {
                    400 => "InvalidArgumentError: Bad Request",
                    403 => "PermissionError: Forbidden",
                    404 => "NotFoundError: Not Found",
                    _ => "Error: Request failed",
                };
                let _ = notice::show(&page, message, Kind::Plain);
            }
        },
        |xhr| {
            xhr.set_request_header("Content-Type", "application/x-www-form-urlencoded")?;
            listen(xhr, "progress", move |event| {
                if let Some(xhr) = event
                    .target()
                    .and_then(|v| v.dyn_into::<XmlHttpRequest>().ok())
                    && let Ok(Some(text)) = xhr.response_text()
                {
                    out.set_text_content(Some(&text));
                }
            })?;
            xhr.send_with_opt_str(Some(&body))
        },
    );
    if sent.is_err() {
        busy(view, &button, false)?;
        notice::show(view, "Error: Request failed", Kind::Plain)?;
    }
    sent
}

fn click(view: &Element, target: &Element) -> Result {
    if let Some(open) = view.query_selector(".cbi-dropdown[open]")?
        && !open.contains(Some(target))
    {
        changes::fold(&open)?;
    }
    let Some(button) = target.closest(".diag-action > .cbi-button")? else {
        return Ok(());
    };
    if button.has_attribute("disabled") || !view.contains(Some(&button)) {
        return Ok(());
    }
    let action = if button.class_list().contains("cbi-dropdown") {
        match changes::choose(&button, target)? {
            changes::Choice::Run(tool) => Some(tool),
            changes::Choice::Select(_) => {
                button.set_attribute("data-changed", "true")?;
                None
            }
            changes::Choice::Toggle => None,
        }
    } else {
        Some(attr(&button, "data-tool")?)
    };
    if let Some(tool) = action {
        run(view, button, &tool)?;
    }
    Ok(())
}

fn keydown(key: &KeyboardEvent, el: &Element) -> Result {
    let Some(menu) = el.closest(".diag-action .cbi-dropdown")? else {
        return Ok(());
    };
    if menu.has_attribute("disabled") {
        return Ok(());
    }
    let open = menu.has_attribute("open");
    match key.key().as_str() {
        "Escape" if open => changes::fold(&menu)?,
        "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" if !open => {
            changes::open_dropdown(&menu)?
        }
        "ArrowUp" | "ArrowDown" if open => {
            let next = if key.key() == "ArrowUp" {
                el.previous_element_sibling()
            } else {
                el.next_element_sibling()
            };
            if let Some(next) = next.filter(|n| n.has_attribute("data-value")) {
                changes::highlight(&menu, &next)?;
            }
        }
        "Enter" | " " if open => {
            if let changes::Choice::Select(_) = changes::choose(&menu, el)? {
                menu.set_attribute("data-changed", "true")?;
            }
        }
        _ => return Ok(()),
    }
    key.prevent_default();
    Ok(())
}

pub(super) fn activate(doc: &Document) -> Result {
    let Some(view) = doc.query_selector("#view[data-diagnostics]")? else {
        return Ok(());
    };
    let menus = view.query_selector_all(".diag-action .cbi-dropdown")?;
    for i in 0..menus.length() {
        let menu = menus.item(i).ok_or(JsValue::NULL)?.dyn_into::<Element>()?;
        let selected = menu.query_selector("li[selected]")?.ok_or(JsValue::NULL)?;
        js_sys::Reflect::set(
            &menu,
            &"value".into(),
            &attr(&selected, "data-value")?.into(),
        )?;
    }
    notice::attach(&doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?)?;
    listen(doc, "click", move |ev| {
        if let Some(target) = ev.target().and_then(|e| e.dyn_into::<Element>().ok()) {
            let _ = click(&view, &target);
        }
    })?;
    listen(doc, "keydown", move |ev| {
        if let Some(key) = ev.dyn_ref::<KeyboardEvent>()
            && let Some(el) = ev.target().and_then(|t| t.dyn_into::<Element>().ok())
        {
            let _ = keydown(key, &el);
        }
    })
}
