//! Reconnection watches the browser's own authority. No polling path can
//! send another reboot request, even after an ambiguous transport failure.
use crate::{changes, html::escape, listen, notice, post, status};
use js_sys::{JSON, Reflect};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlElement, HtmlImageElement};

const GRACE_MS: i32 = 5_000;
const PROBE_MS: i32 = 1_000;
const WARNING_MS: i32 = 150_000;

fn label(view: &Element, key: &str) -> String {
    view.get_attribute(&format!("data-{key}"))
        .unwrap_or_default()
}

fn describe(view: &Element, panel: &Element, late: bool) {
    let (class, key) = if late {
        ("spinning alert-message warning", "late")
    } else {
        ("spinning", "waiting")
    };
    let title = escape(&label(view, "title"));
    let detail = escape(&label(view, key));
    panel.set_inner_html(&format!(
        r#"<h4>{title}</h4><p class="{class}">{detail}</p>"#
    ));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scheme {
    Http,
    Https,
}
impl Scheme {
    fn prefix(self) -> &'static str {
        match self {
            Self::Http => "http://",
            Self::Https => "https://",
        }
    }
}
fn prefer(secure: bool, http: bool, https: bool) -> Option<Scheme> {
    if https {
        Some(Scheme::Https)
    } else if !secure && http {
        Some(Scheme::Http)
    } else {
        None
    }
}

struct Watch {
    host: String,
    secure: bool,
    interval: i32,
}

impl Watch {
    fn start(view: &Element) -> Result<(), JsValue> {
        let location = web_sys::window().ok_or(JsValue::NULL)?.location();
        let seconds = label(view, "interval")
            .parse::<i32>()
            .unwrap_or(5)
            .clamp(1, 86400);
        let watch = Self {
            host: location.host()?,
            secure: location.protocol()? == "https:",
            interval: seconds * 1000,
        };
        let doc = view.owner_document().ok_or(JsValue::NULL)?;
        changes::later(GRACE_MS, move || {
            let _ = watch.poll(doc);
        })
    }

    fn poll(self, doc: Document) -> Result<(), JsValue> {
        let window = doc.default_view().ok_or(JsValue::NULL)?;
        let template = doc
            .get_element_by_id("reconnect-status")
            .ok_or(JsValue::NULL)?;
        template.set_outer_html(&template.inner_html());
        let refresh = doc.get_element_by_id("refresh").ok_or(JsValue::NULL)?;
        let state = Rc::new(status::Poll::default());
        let period = self.interval;
        let timer = state.clone();
        let tick = move || {
            if timer.request(false) && self.probe(timer.clone()).is_err() {
                timer.finish();
            }
        };
        tick();
        status::install(&window, refresh, state, period, tick)
    }

    fn image(&self, scheme: Scheme) -> Result<HtmlImageElement, JsValue> {
        let image = HtmlImageElement::new()?;
        image.set_referrer_policy("no-referrer");
        image.set_src(&format!(
            "{}{}/luci-static/resources/icons/loading.svg?{}",
            scheme.prefix(),
            self.host,
            js_sys::Date::now()
        ));
        Ok(image)
    }

    fn probe(&self, state: Rc<status::Poll>) -> Result<(), JsValue> {
        let http = if self.secure {
            None
        } else {
            Some(self.image(Scheme::Http)?)
        };
        let https = self.image(Scheme::Https)?;
        // Keep images alive for one bounded round. No network callback or
        // retained listener from a previous round can redirect the browser.
        let host = self.host.clone();
        let secure = self.secure;
        changes::later(PROBE_MS, move || {
            if !state.finish() {
                return;
            }
            let loaded = |image: &HtmlImageElement| image.complete() && image.natural_width() > 0;
            if let Some(scheme) = prefer(secure, http.as_ref().is_some_and(loaded), loaded(&https))
                && let Some(win) = web_sys::window()
            {
                let _ = win
                    .location()
                    .set_href(&format!("{}{host}/", scheme.prefix()));
            }
        })
    }
}

pub(super) fn reconnect(view: &Element, panel: &Element) -> Result<(), JsValue> {
    let warning = view
        .owner_document()
        .ok_or(JsValue::NULL)?
        .create_element("p")?;
    warning.set_class_name("alert-message warning");
    warning.set_text_content(Some(&label(view, "late")));
    let target = panel.clone();
    changes::later(WARNING_MS, move || {
        let _ = target.append_child(&warning);
    })?;
    Watch::start(view)
}

fn waiting(view: Element, dialog: &Element) -> Result<(), JsValue> {
    let doc = view.owner_document().ok_or(JsValue::NULL)?;
    let panel = doc.create_element("div")?;
    panel.set_class_name("modal");
    panel.set_attribute("role", "dialog")?;
    panel.set_attribute("aria-modal", "true")?;
    panel.set_attribute("data-reboot-panel", "")?;
    describe(&view, &panel, false);
    dialog.append_child(&panel)?;
    dialog.set_attribute("data-busy", "")?;
    changes::present(dialog, "[data-reboot-panel]")?;
    let watch = Watch::start(&view);
    changes::later(WARNING_MS, move || describe(&view, &panel, true))?;
    watch
}

fn result(text: &str) -> Option<i32> {
    let response = JSON::parse(text).ok()?;
    let code = Reflect::get(&response, &"result".into()).ok()?.as_f64()?;
    let value = code as i32;
    (f64::from(value) == code).then_some(value)
}

fn complete(
    view: Element,
    button: Element,
    dialog: &Element,
    code: u16,
    text: &str,
) -> Result<(), JsValue> {
    button.class_list().remove_1("spinning")?;
    let outcome = (code == 200).then(|| result(text)).flatten();
    // An explicit rejection is safe to correct. A lost reply may mean
    // the action already happened; leave it disabled until a fresh page.
    if outcome.is_some() || matches!(code, 400 | 403 | 404) {
        button.remove_attribute("disabled")?;
    }
    let message = match outcome {
        Some(0) => return waiting(view, dialog),
        Some(n) => label(&view, "rejected").replace("%d", &n.to_string()),
        None if code == 403 => label(&view, "denied"),
        None => label(&view, "failure"),
    };
    notice::show(&view, &message, notice::Kind::Plain)
}

pub(super) fn activate(doc: &Document) -> Result<(), JsValue> {
    let Some(view) = doc.query_selector("[data-reboot]")? else {
        return Ok(());
    };
    let button = view.query_selector("button")?.ok_or(JsValue::NULL)?;
    if button.has_attribute("disabled") {
        return Ok(());
    }
    let dialog = changes::overlay(doc)?;
    notice::attach(&doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?)?;
    let control = button.clone();
    listen(&control, "click", move |_| {
        if button.has_attribute("disabled") || dialog.has_attribute("data-busy") {
            return;
        }
        if button.set_attribute("disabled", "").is_err() {
            return;
        }
        let _ = button.unchecked_ref::<HtmlElement>().blur();
        let _ = button.class_list().add_1("spinning");
        let source = view.clone();
        let target = button.clone();
        let overlay = dialog.clone();
        let body = format!("token={}&action=reboot", label(&view, "token"));
        if post(
            "/cgi-bin/luci/admin/system/reboot",
            &body,
            35_000,
            move |code, text| {
                let _ = complete(source, target, &overlay, code, &text);
            },
        )
        .is_err()
        {
            let _ = complete(view.clone(), button.clone(), &dialog, 0, "");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choose_reachable_tls_without_downgrading_secure_pages() {
        for secure in [true, false] {
            for http in [true, false] {
                for https in [true, false] {
                    let target = prefer(secure, http, https);
                    assert_eq!(target == Some(Scheme::Https), https);
                    assert_eq!(target == Some(Scheme::Http), !secure && http && !https);
                }
            }
        }
    }
}
