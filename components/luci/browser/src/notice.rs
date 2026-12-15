//! Notifications shared by the process table and system editors.
//! Their messages, including service names, must be DOM text.
use crate::listen;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::Element;

pub(super) enum Kind {
    Text,
    Plain,
    Info,
    Danger,
    Warning,
    Notice,
}

pub(super) fn show(view: &Element, message_text: &str, kind: Kind) -> Result<(), JsValue> {
    render(view, None, message_text, kind).map(drop)
}

pub(super) fn timed(
    view: &Element,
    title: &str,
    detail: &str,
    kind: Kind,
    ms: i32,
) -> Result<(), JsValue> {
    let message = render(view, Some(title), detail, kind)?;
    crate::changes::later(ms, move || {
        let _ = message.class_list().remove_1("fade-in");
        let _ = message.class_list().add_1("fade-out");
        let _ = crate::changes::later(0, move || message.remove());
    })
}

fn render(
    view: &Element,
    title: Option<&str>,
    message_text: &str,
    kind: Kind,
) -> Result<Element, JsValue> {
    let doc = view.owner_document().ok_or(JsValue::NULL)?;
    let main = doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?;
    let message = doc.create_element("div")?;
    message.set_class_name(match kind {
        Kind::Plain | Kind::Text => "alert-message fade-in",
        Kind::Info => "alert-message fade-in info",
        Kind::Warning => "alert-message fade-in warning",
        Kind::Notice => "alert-message fade-in notice",
        Kind::Danger => "alert-message fade-in danger",
    });
    message.set_attribute("style", "display:flex")?;
    let text = doc.create_element("div")?;
    text.set_attribute("style", "flex:10")?;
    if let Some(label) = title {
        let h = doc.create_element("h4")?;
        h.set_text_content(Some(label));
        text.append_child(&h)?;
    }
    if matches!(kind, Kind::Text) {
        text.set_text_content(Some(message_text));
    } else if !message_text.is_empty() || title.is_none() {
        let p = doc.create_element(if matches!(kind, Kind::Notice) {
            "div"
        } else {
            "p"
        })?;
        p.set_text_content(Some(message_text));
        text.append_child(&p)?;
    }
    message.append_child(&text)?;
    let actions = doc.create_element("div")?;
    actions.set_attribute("style", "flex:1 1 auto; display:flex")?;
    let dismiss = doc.create_element("button")?;
    dismiss.set_class_name("btn");
    dismiss.set_attribute("data-dismiss-notice", "")?;
    dismiss.set_attribute("style", "margin-left:auto; margin-top:auto")?;
    dismiss.set_text_content(view.get_attribute("data-dismiss").as_deref());
    actions.append_child(&dismiss)?;
    message.append_child(&actions)?;
    main.insert_before(&message, main.first_child().as_ref())?;
    Ok(message)
}

pub(super) fn attach(main: &Element) -> Result<(), JsValue> {
    listen(main, "animationend", move |event| {
        if let Some(e) = event.target().and_then(|t| t.dyn_into::<Element>().ok())
            && e.class_list().contains("fade-out")
        {
            e.remove();
        }
    })?;
    listen(main, "click", move |event| {
        let Some(node) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return;
        };
        if node.has_attribute("data-dismiss-notice")
            && let Ok(Some(message)) = node.closest(".alert-message")
        {
            let _ = message.class_list().add_1("fade-out");
        }
    })
}
