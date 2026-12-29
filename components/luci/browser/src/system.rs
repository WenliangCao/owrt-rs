//! Browser ownership ends at the form. Only the native CGI resolves
//! section identities, installed choices, timezones and write permissions.
mod choices;
pub(super) mod dhcp;
mod dialog;
mod files;
mod fw;
mod grid;
mod instances;
pub(super) mod interfaces;
mod ipset;
mod leds;
mod mounts;
mod routing;
pub(super) mod switch;
mod widgets;
pub(super) mod wireless;
use crate::{
    changes::{self, Action},
    listen, post,
    status::{self, Poll},
    tabs,
    value::Value,
};
use js_sys::{Date, Reflect, encode_uri_component};
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, Event, HtmlElement, Window, XmlHttpRequest};

const PATH: &str = "/cgi-bin/luci/admin/system/system";

fn child(el: &Element, selector: &str) -> Result<Element, JsValue> {
    el.query_selector(selector)?.ok_or(JsValue::NULL)
}

fn attr(el: &Element, key: &str) -> Result<String, JsValue> {
    el.get_attribute(key).ok_or(JsValue::NULL)
}

fn value(el: &Element) -> Result<String, JsValue> {
    Reflect::get(el, &"value".into())?
        .as_string()
        .ok_or(JsValue::NULL)
}

fn target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

#[derive(Clone)]
struct Editor {
    view: Element,
    labels: Value,
}

impl Editor {
    fn new(view: &Element) -> Result<Self, JsValue> {
        Ok(Self {
            view: view.clone(),
            labels: Value(js_sys::JSON::parse(&attr(view, "data-messages")?)?),
        })
    }
    fn tr(&self, key: &str) -> String {
        self.labels.get(key).raw()
    }

    fn error(&self, message: &str) -> Result<(), JsValue> {
        use crate::html::escape;
        let doc = self.view.owner_document().ok_or(JsValue::NULL)?;
        let overlay = changes::overlay(&doc)?;
        if let Some(old) = overlay.query_selector(".form-error")? {
            old.remove()
        }
        let panel = doc.create_element("div")?;
        panel.set_class_name("modal form-error");
        panel.set_attribute("role", "dialog")?;
        panel.set_attribute("aria-modal", "true")?;
        let label = |key: &str| escape(&self.tr(key));
        panel.set_inner_html(&format!(r#"<h4>{}</h4><p>{}</p><p><em style="white-space:pre-wrap">{}</em></p><div class="right"><button class="cbi-button" data-action="close">{}</button></div>"#,label("Save error"),label("An error occurred while saving the form:"),escape(message),label("Dismiss")));
        overlay.append_child(&panel)?;
        changes::present(&overlay, ".form-error")
    }

    fn request(
        &self,
        button: &Element,
        body: &str,
        done: impl FnOnce(String) -> Result<(), JsValue> + 'static,
    ) -> Result<(), JsValue> {
        if self.view.has_attribute("data-pending") || status::applying(&self.view) {
            return Ok(());
        }
        let token = attr(&self.view, "data-token")?;
        let path = web_sys::window()
            .ok_or(JsValue::NULL)?
            .location()
            .pathname()?;
        self.view.set_attribute("data-pending", "")?;
        button.set_attribute("disabled", "")?;
        button.class_list().add_1("spinning")?;
        let _ = button.dyn_ref::<HtmlElement>().map(HtmlElement::blur);
        let finish = |view: &Element, control: &Element| {
            let _ = view.remove_attribute("data-pending");
            let _ = control.remove_attribute("disabled");
            let _ = control.class_list().remove_1("spinning");
        };
        let control = button.clone();
        let editor = self.clone();
        let result = post(
            &path,
            &format!("token={token}&{body}"),
            30_000,
            move |code, reply| {
                finish(&editor.view, &control);
                if code != 200 || done(reply).is_err() {
                    let _ = editor.error(&format!("{} ({code})", editor.tr("Request failed")));
                }
            },
        );
        if result.is_err() {
            finish(&self.view, button);
        }
        result
    }

    fn save(&self, button: &Element, apply: Option<Action>) -> Result<(), JsValue> {
        if self.view.has_attribute("data-interfaces") {
            return interfaces::save(self, button, apply);
        }
        if self.view.has_attribute("data-wireless") {
            return wireless::save(self, button, apply);
        }
        if self.view.has_attribute("data-switches") {
            return switch::submit(self, button, apply);
        }
        let remove = button.get_attribute("data-remove");
        if let Some(problem) = self.validate(remove.as_deref())? {
            return self.error(&problem);
        }
        let action = if let Some(id) = remove {
            format!("remove&section={}", String::from(encode_uri_component(&id)))
        } else if button.has_attribute("data-add") {
            "add".to_owned()
        } else {
            "save".to_owned()
        };
        let before = String::from(encode_uri_component(&attr(&self.view, "data-before")?));
        let values = String::from(encode_uri_component(&self.values()?.compact()));
        self.request(
            button,
            &format!("action={action}&before={before}&values={values}"),
            move |reply| changes::saved(&reply, apply),
        )
    }

    fn click(&self, el: &Element) -> Result<(), JsValue> {
        if let Some(menu) = self.view.query_selector(".cbi-dropdown[open]")?
            && !menu.contains(Some(el))
        {
            changes::fold(&menu)?
        }
        if el.closest("[disabled]")?.is_some() || self.view.has_attribute("data-pending") {
            return Ok(());
        }
        if let Some(sync) = el.get_attribute("data-sync") {
            let body = match sync.as_str() {
                "browser" => format!("action=browser&epoch={}", (Date::now() / 1000.).floor()),
                "ntp" => "action=ntp".to_string(),
                _ => return Ok(()),
            };
            return self.request(el, &body, |_| Ok(()));
        }
        if let Some(menu) = el.closest(".cbi-page-actions .cbi-dropdown")? {
            if let Some(action) = changes::combo(&menu, el)? {
                self.save(&menu, Some(action))?;
            }
        } else if el.class_list().contains("cbi-button-save")
            || el.has_attribute("data-add")
            || el.has_attribute("data-remove")
        {
            self.save(el, None)?;
        } else if el.class_list().contains("cbi-button-reset") {
            if self.view.has_attribute("data-sections") {
                let _ = el.dyn_ref::<HtmlElement>().map(HtmlElement::blur);
                return widgets::reset_sections(&self.view);
            }
            web_sys::window()
                .ok_or(JsValue::NULL)?
                .location()
                .reload()?;
        } else if let Some(choices) = el.closest(".cbi-value .cbi-dropdown")? {
            widgets::network(&choices, el)?;
        } else if let Some(list) = el.closest(".cbi-dynlist")?
            && el.class_list().contains("cbi-button-add")
        {
            self.add(&list)?;
        }
        Ok(())
    }
}

fn show_time(input: &Element, seconds: f64) -> Result<(), JsValue> {
    let render = status::formatter(input)?;
    let date = Date::new(&(seconds * 1000.).into());
    Reflect::set(
        input,
        &"value".into(),
        &render.call1(&JsValue::UNDEFINED, &date)?,
    )?;
    Ok(())
}

// A partial reply may replace a form only after the route and session
// are both verified. Checked apply owns the displayed review until it ends.
fn update_form(
    view: &Element,
    selector: &str,
    reply: &str,
    apply: Option<Action>,
) -> Result<bool, JsValue> {
    use web_sys::{DomParser, SupportedType};
    let parsed = DomParser::new()?.parse_from_string(reply, SupportedType::TextHtml)?;
    let fresh = parsed.query_selector(selector)?.ok_or(JsValue::NULL)?;
    if attr(view, "data-token")? != attr(&fresh, "data-token")? {
        return Err(JsValue::NULL);
    }
    if parsed
        .query_selector("[data-indicator=uci-changes]")?
        .is_some()
    {
        if apply.is_some() {
            changes::saved(reply, apply)?;
            return Ok(false);
        }
        changes::install_parsed_review(&parsed)?;
    } else if view.owner_document().is_some_and(|doc| {
        doc.query_selector("[data-indicator=uci-changes]")
            .ok()
            .flatten()
            .is_some()
    }) {
        changes::saved("", None)?;
        return Ok(false);
    }
    view.set_attribute("data-before", &attr(&fresh, "data-before")?)?;
    view.set_text_content(None);
    while let Some(node) = fresh.first_child() {
        view.append_child(&node)?;
    }
    Ok(true)
}

fn poll_text(
    poll: &Rc<Poll>,
    view: &Element,
    url: &str,
    receive: impl FnOnce(String) + 'static,
) -> Result<(), JsValue> {
    poll_reply(poll, view, url, move |body| {
        if let Some(text) = body {
            receive(text);
        }
    })
}

// A failed request and a successful, empty lease snapshot are different.
// Paused and superseded replies still never reach the view.
fn poll_reply(
    poll: &Rc<Poll>,
    view: &Element,
    url: &str,
    receive: impl FnOnce(Option<String>) + 'static,
) -> Result<(), JsValue> {
    if status::applying(view) || !poll.request(false) {
        return Ok(());
    }
    let request = || {
        let xhr = XmlHttpRequest::new()?;
        xhr.open("GET", url)?;
        xhr.set_timeout(10_000);
        let reply = xhr.clone();
        let owner = poll.clone();
        let end = Closure::<dyn FnMut(Event)>::once(move |_| {
            if owner.finish() {
                let body = if reply.status().ok() == Some(200) {
                    reply.response_text().ok().flatten()
                } else {
                    None
                };
                receive(body);
            }
        });
        xhr.set_onloadend(Some(end.as_ref().unchecked_ref()));
        xhr.send()?;
        let _ = end.into_js_value();
        Ok(())
    };
    let result = request();
    if result.is_err() {
        poll.finish();
    }
    result
}

fn bind(view: &Element) -> Result<Rc<Editor>, JsValue> {
    let page = Rc::new(Editor::new(view)?);
    let editor = page.clone();
    listen(view, "click", move |e| {
        if let Some(el) = target(&e) {
            let _ = editor.click(&el);
        }
    })?;
    widgets::attach(&page)?;
    Ok(page)
}

// The ASU package editor is not a UCI form: only the dynamic-list
// input, keyboard and ordering behaviours are shared.
pub(super) fn bind_packages(panel: &Element) -> Result<(), JsValue> {
    panel.set_attribute("data-messages", "{}")?;
    bind(panel).map(|_| ())
}

pub(super) fn packages(panel: &Element) -> Result<Vec<String>, JsValue> {
    widgets::entries(&child(panel, "[data-name=packages] .cbi-dynlist")?)
}

pub(super) fn sections(doc: &web_sys::Document) -> Result<(), JsValue> {
    if let Some(view) = doc.query_selector("#view[data-migrate-snat]")? {
        let form = Editor::new(&view)?;
        let panel = changes::overlay(doc)?;
        let body = format!("migrate=snat&before={}", attr(&view, "data-before")?);
        panel.insert_adjacent_html("beforeend", &child(&view, "template")?.inner_html())?;
        let button = child(&panel, ".snat-migration button")?;
        listen(&button, "click", move |event| {
            if let Some(button) = target(&event) {
                let _ = form.request(&button, &body, |reply| {
                    changes::saved(&reply, Some(Action::Unchecked))
                });
            }
        })?;
        changes::present(&panel, ".snat-migration")?;
    } else if let Some(view) = doc.query_selector("#view[data-sections]")? {
        bind(&view)?;
    } else if let Some(view) = doc.query_selector(
        "#view[data-leds],#view[data-mounts],#view[data-routes],#view[data-ipsets],#view[data-policy],#view[data-dns],#view[data-dhcp]",
    )? {
        dialog::attach(doc, &view)?;
    }
    Ok(())
}

pub(super) fn attach(
    window: &Window,
    view: &Element,
    refresh: Element,
    poll: Rc<Poll>,
) -> Result<(), JsValue> {
    tabs::attach(window, view.clone())?;
    let input = child(view, "#localtime")?;
    let t = attr(&input, "data-clock")?
        .parse::<f64>()
        .map_err(|_| JsValue::NULL)?;
    let _ = show_time(&input, t);
    let page = bind(view)?;
    status::schedule(window, refresh, poll.clone(), 5000, move |_| {
        let clock = input.clone();
        let _ = poll_text(&poll, &page.view, &format!("{PATH}?clock=1"), move |body| {
            if let Ok(t) = body.parse::<i64>() {
                let _ = show_time(&clock, t as f64);
            }
        });
    })
    .map(drop)
}
