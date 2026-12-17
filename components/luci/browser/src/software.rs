//! LuCI Software. The table and package graph live in the browser; only
//! the authenticated endpoint can read files or pass typed jobs to cgi-io.
mod details;
mod model;
mod operations;
mod table;

use crate::{changes, html::escape, listen, sort, value::Value};
use js_sys::{Array, JSON, Promise, Reflect, futures::spawn_local};
use model::{Action, Database, Dependency, Filter, Index, Package, Tab};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    Document, Element, HtmlInputElement, KeyboardEvent, RequestCache, RequestInit, RequestRedirect,
    Response, UrlSearchParams,
};

const PATH: &str = "/cgi-bin/luci/admin/system/package-manager";
type Result<T = ()> = std::result::Result<T, JsValue>;

fn child(el: &Element, selector: &str) -> Result<Element> {
    el.query_selector(selector)?.ok_or(JsValue::NULL)
}
fn attr(el: &Element, key: &str) -> Result<String> {
    el.get_attribute(key).ok_or(JsValue::NULL)
}
fn string(value: &Value, key: &str) -> Result<String> {
    value.get(key).0.as_string().ok_or(JsValue::NULL)
}

enum Phase {
    Loading,
    Idle,
    Busy,
    Picking,
    Detail {
        verb: &'static str,
        name: String,
        extra: Vec<String>,
    },
    Manual(String),
    Remove(String),
    Config(String),
    Review(String),
    Result(Option<String>),
    Error,
}

struct App {
    view: Element,
    panel: Element,
    overlay: Element,
    labels: Value,
    apk: bool,
    writable: bool,
    phase: RefCell<Phase>,
    data: RefCell<Database>,
    rows: RefCell<Vec<(usize, Action)>>,
    tab: Cell<Tab>,
    pattern: RefCell<String>,
    offset: Cell<usize>,
    delay: Cell<u64>,
}

fn format_label(label: &str, args: &[&str]) -> String {
    // Substitute into the template only. A literal %s in a file name or
    // description must never consume a later argument.
    let mut out = String::new();
    let mut rest = label;
    for arg in args {
        let Some(i) = rest.find('%') else { break };
        let Some(mark) = ["%1024mB", "%h", "%d", "%s"]
            .into_iter()
            .find(|m| rest[i..].starts_with(m))
        else {
            break;
        };
        out.push_str(&rest[..i]);
        out.push_str(arg);
        rest = &rest[i + mark.len()..];
    }
    out.push_str(rest);
    out
}

impl App {
    fn label(&self, key: &str) -> String {
        self.labels.get(key).raw()
    }
    fn t(&self, key: &str) -> String {
        escape(&self.label(key))
    }
    fn rich(&self, key: &str, args: &[&str]) -> String {
        let mut html = self.t(key);
        for tag in ["em", "strong", "code"] {
            for start in ["", "/"] {
                html = html.replace(&format!("&lt;{start}{tag}&gt;"), &format!("<{start}{tag}>"));
            }
        }
        format_label(&html, args)
    }
    fn disabled(&self) -> &'static str {
        if self.writable { "" } else { " disabled" }
    }
    fn input(&self, name: &str) -> Result<HtmlInputElement> {
        child(&self.view, &format!("input[name={name}]"))?
            .dyn_into()
            .map_err(Into::into)
    }
    fn open(&self, content: &str, phase: Phase) -> Result {
        self.phase.replace(phase);
        self.overlay.set_attribute("data-busy", "")?;
        self.panel.set_inner_html(content);
        self.overlay.append_child(&self.panel)?;
        changes::present(&self.overlay, "[data-software-panel]")
    }
    fn close(&self) -> Result {
        self.overlay.remove_attribute("data-busy")?;
        self.panel.remove();
        self.panel.set_text_content(None);
        self.phase.replace(Phase::Idle);
        changes::close(&self.overlay)
    }
    fn failed(&self) {
        let _=self.open(&format!(r#"<h4>{}</h4><p>{}</p><div class="button-row"><div class="btn" data-ui="cancel">{}</div></div>"#,self.t("errors"),self.t("error"),self.t("dismiss")),Phase::Error);
    }
    // Same-origin POST, no redirects and no automatic retry of a write.
    fn send(&self, cmd: &Array) -> Result<Promise> {
        let params = UrlSearchParams::new()?;
        params.append("token", &attr(&self.view, "data-token")?);
        params.append(
            "command",
            &JSON::stringify(cmd)?.as_string().ok_or(JsValue::NULL)?,
        );
        let init = RequestInit::new();
        init.set_method("POST");
        init.set_redirect(RequestRedirect::Error);
        init.set_cache(RequestCache::NoStore);
        init.set_body_opt_str(Some(&params.to_string().as_string().ok_or(JsValue::NULL)?));
        let headers = js_sys::Object::new();
        Reflect::set(
            &headers,
            &"Content-Type".into(),
            &"application/x-www-form-urlencoded".into(),
        )?;
        init.set_headers(&headers);
        Ok(web_sys::window()
            .ok_or(JsValue::NULL)?
            .fetch_with_str_and_init(PATH, &init))
    }
    async fn request(&self, cmd: &Array) -> Result<Value> {
        let response = self.send(cmd)?.await?.dyn_into::<Response>()?;
        if !response.ok() {
            return Err(JsValue::NULL);
        }
        Ok(Value(response.json()?.await?))
    }
    fn refresh(self: &Rc<Self>) -> Result {
        self.phase.replace(Phase::Loading);
        self.status(&format!(
            r#"<div class="spinning">{}</div>"#,
            self.t("loading")
        ))?;
        let app = self.clone();
        spawn_local(async move {
            if app.load().await.is_err() {
                let _ = app.status(&app.t("error"));
                app.phase.replace(Phase::Idle);
            }
        });
        Ok(())
    }
    async fn load(&self) -> Result {
        let requests = Array::new();
        for op in ["space", "list-available", "list-installed"] {
            let reply = self.send(&Array::of1(&op.into()))?;
            requests.push(&reply);
        }
        let replies = Array::from(&Promise::all(&requests).await?);
        let response = |i| -> Result<Response> {
            let reply = replies.get(i).dyn_into::<Response>()?;
            reply.ok().then_some(reply).ok_or(JsValue::NULL)
        };
        self.space(&Value(response(0)?.json()?.await?))?;
        let parse = |raw: JsValue| {
            Index::parse(&raw.as_string().ok_or(JsValue::NULL)?).ok_or(JsValue::NULL)
        };
        let available = parse(response(1)?.text()?.await?)?;
        let installed = parse(response(2)?.text()?.await?)?;
        self.data.replace(Database::new(available, installed));
        self.phase.replace(Phase::Idle);
        self.filter()
    }
    fn idle(&self) -> bool {
        matches!(*self.phase.borrow(), Phase::Idle)
    }
    fn click(self: &Rc<Self>, el: &Element) -> Result {
        if !self.idle() || el.has_attribute("disabled") {
            return Ok(());
        }
        if el.has_attribute("data-mode") {
            return self.mode(el);
        }
        if el.has_attribute("data-sortable-row") {
            return sort::clicked(el);
        }
        match attr(el, "data-ui")?.as_str() {
            "prev" => self.page(self.offset.get().saturating_sub(table::PAGE)),
            "next" => self.page(self.offset.get() + table::PAGE),
            "clear" => {
                self.input("filter")?.set_value("");
                self.filter()
            }
            "detail" => self.detail(&attr(el, "data-package")?, &attr(el, "data-action")?),
            "remove" => self.remove(&attr(el, "data-package")?),
            "config" => self.configure(),
            "manual" if self.writable => self.manual(),
            "update" if self.writable => self.execute("update", Array::of1(&"update".into()), None),
            "upload" if self.writable => self.browse(),
            _ => Ok(()),
        }
    }
}

pub(super) fn activate(doc: &Document) -> Result {
    let Some(view) = doc.query_selector("[data-software]")? else {
        return Ok(());
    };
    let panel = doc.create_element("div")?;
    panel.set_class_name("modal");
    for (k, v) in [
        ("role", "dialog"),
        ("aria-modal", "true"),
        ("data-software-panel", ""),
    ] {
        panel.set_attribute(k, v)?;
    }
    let app = Rc::new(App {
        labels: Value(JSON::parse(&attr(&view, "data-labels")?)?),
        apk: attr(&view, "data-software")? == "apk",
        writable: !child(&view, "input[name=install]")?.has_attribute("disabled"),
        view: view.clone(),
        panel: panel.clone(),
        overlay: changes::overlay(doc)?,
        phase: RefCell::new(Phase::Loading),
        data: RefCell::default(),
        rows: RefCell::default(),
        tab: Cell::new(Tab::Available),
        pattern: RefCell::default(),
        offset: Cell::new(0),
        delay: Cell::new(0),
    });
    let input = app.input("filter")?;
    if let Some(window) = web_sys::window()
        && let Some(q) = UrlSearchParams::new_with_str(&window.location().search()?)?.get("query")
    {
        input.set_value(&q);
    }
    let a = app.clone();
    listen(&input, "input", move |_| {
        let id = a.delay.get().wrapping_add(1);
        a.delay.set(id);
        let a = a.clone();
        let _ = changes::later(250, move || {
            if a.delay.get() == id && a.idle() {
                let _ = a.filter();
            }
        });
    })?;
    let a = app.clone();
    listen(&app.input("install")?.into(), "keydown", move |event| {
        if a.idle()
            && a.writable
            && event
                .dyn_ref::<KeyboardEvent>()
                .is_some_and(|e| e.key() == "Enter")
        {
            let _ = a.manual();
        }
    })?;
    let a = app.clone();
    listen(&view, "change", move |_| {
        if a.idle() {
            let _ = a.filter();
        }
    })?;
    for (container, dialog, selector) in [
        (&view, false, "[data-ui],[data-mode],th[data-sortable-row]"),
        (&panel, true, "[data-ui]"),
    ] {
        let a = app.clone();
        listen(container, "click", move |event| {
            let Some(node) = event
                .target()
                .and_then(|e| e.dyn_into::<Element>().ok())
                .and_then(|el| el.closest(selector).ok().flatten())
            else {
                return;
            };
            event.prevent_default();
            let result = if dialog {
                a.dialog(&node)
            } else {
                a.click(&node)
            };
            if result.is_err() {
                a.failed();
            }
        })?;
    }
    let a = app.clone();
    listen(&panel, "change", move |event| {
        if event
            .target()
            .and_then(|e| e.dyn_into::<HtmlInputElement>().ok())
            .is_some_and(|i| i.type_() == "file")
            && a.selected().is_err()
        {
            a.failed();
        }
    })?;
    app.refresh()
}

#[cfg(test)]
mod tests {
    use super::format_label;
    #[test]
    fn values_are_not_format_strings() {
        assert_eq!(
            format_label("size %1024mB %h %d", &["3 MiB", "%s", "1"]),
            "size 3 MiB %s 1"
        );
    }
}
