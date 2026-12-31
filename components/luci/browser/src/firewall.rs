//! Read three independent sources once. A failed legacy read does not
//! invalidate the native ruleset, and request completion order is immaterial.
mod expression;
mod format;
pub(super) mod legacy;
mod table;
mod visual;
use crate::value;

use self::format::Labels;
use crate::value::Value;
use crate::{listen, post};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element};

// Read the node from the click instead of capturing it. Otherwise a
// dismissed notice remains reachable through its own Wasm callback.
fn dismiss_notice(event: web_sys::Event) {
    if let Some(button) = event
        .current_target()
        .and_then(|v| v.dyn_into::<Element>().ok())
        && let Ok(Some(notice)) = button.closest(".alert-message")
    {
        notice.remove();
    }
}

struct Snapshot {
    view: Element,
    labels: Labels,
    pending: Cell<u8>,
    legacy: Cell<bool>,
    rules: RefCell<Value>,
}

impl Snapshot {
    fn finish(&self, source: &str, code: u16, data: &str) {
        if code == 200 {
            if source == "ruleset" {
                if let Ok(json) = js_sys::JSON::parse(data) {
                    self.rules.replace(Value(json).get("nftables"));
                }
            } else if data.contains("\n-A ") {
                self.legacy.set(true);
            }
        }
        self.pending.set(self.pending.get() - 1);
        if self.pending.get() == 0 {
            if self.legacy.get() {
                let _ = self.warn();
            }
            self.view
                .set_inner_html(&self.labels.tables(&self.rules.borrow()));
            let _ = visual::activate(&self.view);
        }
    }

    fn warn(&self) -> Result<(), JsValue> {
        let doc = self.view.owner_document().ok_or(JsValue::NULL)?;
        let root = doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?;
        let notice = doc.create_element("div")?;
        notice.set_class_name("alert-message fade-in warning");
        notice.set_attribute("style", "display:flex")?;
        notice.set_inner_html(&format!(r#"<div style="flex:10"><h4>{}</h4><p>{}</p><button class="btn cbi-button">{}</button></div><div style="flex:1 1 auto; display:flex"><button class="btn" style="margin-left:auto; margin-top:auto">{}</button></div>"#,self.labels.text("warning"),self.labels.text("message"),self.labels.text("legacy"),self.labels.text("dismiss")));
        let open = notice.query_selector(".cbi-button")?.ok_or(JsValue::NULL)?;
        let dismiss = notice
            .query_selector("button:not(.cbi-button)")?
            .ok_or(JsValue::NULL)?;
        listen(&open, "click", |_| {
            if let Some(window) = web_sys::window() {
                let _ = window.location().set_href("nftables/iptables");
            }
        })?;
        root.insert_before(&notice, root.first_child().as_ref())?;
        listen(&dismiss, "click", dismiss_notice)
    }
}

pub(super) fn activate(doc: &Document) -> Result<(), JsValue> {
    let Some(view) = doc.query_selector("#view[data-firewall]")? else {
        return Ok(());
    };
    let (token, labels) = settings(&view, "data-firewall")?;
    let sources = ["ruleset", "v4", "v6"];
    let page = Rc::new(Snapshot {
        view,
        labels,
        pending: Cell::new(sources.len() as u8),
        legacy: Cell::new(false),
        rules: RefCell::new(Value(JsValue::UNDEFINED)),
    });
    for source in sources {
        let target = page.clone();
        let body = format!("token={token}&source={source}");
        if post(
            "/cgi-bin/luci/admin/status/nftables",
            &body,
            10_000,
            move |code, data| target.finish(source, code, &data),
        )
        .is_err()
        {
            page.finish(source, 0, "");
        }
    }
    Ok(())
}

fn settings(view: &Element, attribute: &str) -> Result<(String, Labels), JsValue> {
    let token = view.get_attribute("data-token").ok_or(JsValue::NULL)?;
    let dict = Value(js_sys::JSON::parse(
        &view.get_attribute(attribute).ok_or(JsValue::NULL)?,
    )?);
    let labels = Labels(
        js_sys::Object::keys(&js_sys::Object::from(dict.0.clone()))
            .iter()
            .filter_map(|key| {
                let name = key.as_string()?;
                let value = dict.get(&name).0.as_string()?;
                Some((name, value))
            })
            .collect(),
    );
    view.remove_attribute(attribute)?;
    view.remove_attribute("data-token")?;
    Ok((token, labels))
}
