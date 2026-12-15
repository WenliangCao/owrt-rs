//! One-shot commands. The server owns file names, service membership
//! and persistence. A successful write is distinct from the follow-up service action.
use crate::{listen, notice, post, tabs};
use js_sys::{JSON, Reflect, encode_uri_component};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlElement, Window};

fn attr(el: &Element, key: &str) -> Result<String, JsValue> {
    el.get_attribute(key).ok_or(JsValue::NULL)
}

fn tr(el: &Element, key: &str) -> String {
    el.get_attribute(&format!("data-{key}")).unwrap_or_default()
}

fn text(el: &Element) -> Result<String, JsValue> {
    Reflect::get(el, &"value".into())?
        .as_string()
        .ok_or(JsValue::NULL)
}

fn field(view: &Element) -> Result<Element, JsValue> {
    view.query_selector("textarea")?.ok_or(JsValue::NULL)
}

fn encode(s: &str) -> String {
    String::from(encode_uri_component(s))
}

enum Operation {
    Save(String),
    Act { name: String, action: String },
}
impl Operation {
    fn prepare(view: &Element, button: &Element) -> Result<(Self, String), JsValue> {
        let action = attr(button, "data-action")?;
        let token = attr(view, "data-token")?;
        let mut data = format!("token={token}&action={}", encode(&action));
        let op = if action == "save" {
            let content = text(&field(view)?)?;
            let revision = attr(view, "data-revision")?;
            data.push_str(&format!(
                "&revision={}&text={}",
                encode(&revision),
                encode(&content)
            ));
            Self::Save(content)
        } else {
            let name = attr(
                &button.closest("[data-unit]")?.ok_or(JsValue::NULL)?,
                "data-unit",
            )?;
            data.push_str(&format!("&name={}", encode(&name)));
            Self::Act { name, action }
        };
        Ok((op, data))
    }

    fn complete(&self, view: &Element, button: &Element, reply: &str) -> Result<(), JsValue> {
        match self {
            Self::Save(sent) => {
                let body = JSON::parse(reply)?;
                let value = |name: &str| Reflect::get(&body, &name.into());
                let version = value("revision")?.as_string().ok_or(JsValue::NULL)?;
                let saved = value("text")?.as_string().ok_or(JsValue::NULL)?;
                let reloaded = value("reloaded")?.as_bool().ok_or(JsValue::NULL)?;
                let input = field(view)?;
                // Never erase another edit typed during an in-flight request.
                if text(&input)? == *sent {
                    Reflect::set(&input, &"value".into(), &saved.into())?;
                }
                view.set_attribute("data-revision", &version)?;
                notice::show(view, &tr(view, "saved"), crate::notice::Kind::Info)?;
                if !reloaded {
                    failure(
                        view,
                        &attr(view, "data-service")?,
                        &attr(view, "data-effect")?,
                        &tr(view, "command"),
                    )?;
                }
            }
            Self::Act { action, .. } => {
                let (next, class, label) = match action.as_str() {
                    "enable" => ("disable", "positive", "enabled"),
                    "disable" => ("enable", "negative", "disabled"),
                    _ => return Ok(()),
                };
                button.set_attribute("data-action", next)?;
                button.set_class_name(&format!("btn cbi-button-{class}"));
                button.set_text_content(Some(&tr(view, label)));
            }
        }
        Ok(())
    }

    fn failed(&self, view: &Element, code: u16) -> Result<(), JsValue> {
        let reason = tr(
            view,
            match code {
                403 => "denied",
                504 => "timeout",
                _ => "command",
            },
        );
        match self {
            Self::Save(_) => notice::show(
                view,
                &tr(view, "error").replacen("%s", &reason, 1),
                crate::notice::Kind::Plain,
            ),
            Self::Act { name, action } => failure(view, name, action, &reason),
        }
    }
}

fn failure(view: &Element, name: &str, action: &str, reason: &str) -> Result<(), JsValue> {
    let format = tr(view, "action-error");
    let mut parts = format.split("%s");
    let mut message = String::from(parts.next().unwrap_or_default());
    for (part, value) in parts.zip([name, action, reason]) {
        message.push_str(value);
        message.push_str(part);
    }
    notice::show(view, &message, crate::notice::Kind::Plain)
}

fn submit(view: &Element, button: &Element, path: &str) -> Result<(), JsValue> {
    let (op, data) = Operation::prepare(view, button)?;
    let control = button.clone();
    let owner = view.clone();
    post(path, &data, 30000, move |code, reply| {
        let _ = control.remove_attribute("disabled");
        let _ = control.class_list().remove_1("spinning");
        if code != 200 || op.complete(&owner, &control, &reply).is_err() {
            let _ = op.failed(&owner, code);
        }
    })?;
    if let Some(el) = button.dyn_ref::<HtmlElement>() {
        let _ = el.blur();
    }
    button.set_attribute("disabled", "")?;
    button.class_list().add_1("spinning")
}

pub(super) fn activate(window: &Window, doc: &Document) -> Result<(), JsValue> {
    let Some(view) = doc.query_selector("[data-services]")? else {
        return Ok(());
    };
    tabs::attach(window, view.clone())?;
    let main = doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?;
    notice::attach(&main)?;
    let path = window.location().pathname()?;
    let owner = view.clone();
    listen(&view, "click", move |event| {
        if let Some(button) = event.target().and_then(|e| e.dyn_into::<Element>().ok())
            && button.has_attribute("data-action")
            && !button.has_attribute("disabled")
            && submit(&owner, &button, &path).is_err()
        {
            let _ = notice::show(&owner, &tr(&owner, "command"), crate::notice::Kind::Plain);
        }
    })
}
