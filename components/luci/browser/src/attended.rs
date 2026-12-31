//! Attended Sysupgrade. The browser talks directly to the configured
//! providers. Only the existing, authenticated flash endpoint can stage
//! a file, issue a ticket or submit an installation.
mod build;
mod install;
mod model;
mod notice;
mod render;
mod transport;

use crate::{changes, html::escape, listen, system, value::Value};
use js_sys::{Array, JSON, Object, Reflect, futures::spawn_local};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlInputElement, HtmlSelectElement, Window};

type Result<T = ()> = std::result::Result<T, JsValue>;

fn window() -> Result<Window> {
    web_sys::window().ok_or(JsValue::NULL)
}
fn get(node: &Element, key: &str) -> Result<String> {
    node.get_attribute(key).ok_or(JsValue::NULL)
}
fn child(node: &Element, query: &str) -> Result<Element> {
    node.query_selector(query)?.ok_or(JsValue::NULL)
}
fn field(data: &Value, key: &str) -> Result<String> {
    data.get(key)
        .0
        .as_string()
        .filter(|v| !v.is_empty())
        .ok_or(JsValue::NULL)
}
fn put(o: &JsValue, key: &str, value: &JsValue) -> Result {
    Reflect::set(o, &key.into(), value)?
        .then_some(())
        .ok_or(JsValue::NULL)
}
fn strings(data: Value) -> Result<Vec<String>> {
    if !data.is_list() {
        return Err(JsValue::NULL);
    }
    data.items()
        .map(|v| v.0.as_string().ok_or(JsValue::NULL))
        .collect()
}

struct Download {
    url: String,
    sha: String,
}

enum Phase {
    Closed,
    Busy,
    Selection(Vec<model::Candidate>),
    Ready(Download),
    Diagnostic(String),
    Message,
}

struct App {
    view: Element,
    overlay: Element,
    panel: Element,
    labels: Value,
    data: Value,
    firmware: Value,
    phase: RefCell<Phase>,
    // Pending mirror responses must never land in another build's dialog.
    generation: Cell<u64>,
    badge: Element,
    pending: Cell<usize>,
    paused: Cell<bool>,
}

impl App {
    fn label(&self, key: &str) -> String {
        self.labels.get(key).raw()
    }
    fn t(&self, key: &str) -> String {
        escape(&self.label(key))
    }
    fn current(&self, key: &str) -> String {
        self.t(key)
            .replacen("%s", &self.firmware.get("version").text(), 1)
            .replacen("%s", &self.data.get("revision").text(), 1)
    }
    fn advanced(&self) -> bool {
        self.data.get("advanced_mode").raw() == "1"
    }
    fn server(&self) -> Result<String> {
        transport::origin(&field(&self.data, "url")?)
    }
    fn mirrors(&self) -> Result<Vec<String>> {
        let raw = self.data.get("rebuilder");
        match raw.0.as_string() {
            Some(s) if !s.is_empty() => Ok(vec![s]),
            _ if raw.is_list() => strings(raw),
            _ => Ok(Vec::new()),
        }
    }

    fn indicator(&self) -> Result {
        let active = self.pending.get() > 0 && !self.paused.get();
        self.badge
            .set_attribute("data-style", if active { "active" } else { "inactive" })?;
        let label = get(&self.badge, if active { "data-on" } else { "data-off" })?;
        self.badge.set_text_content(Some(&label));
        Ok(())
    }

    fn jobs(&self, pending: usize) -> Result {
        if !self.badge.is_connected() {
            if pending == 0 {
                return Ok(());
            }
            let doc = self.view.owner_document().ok_or(JsValue::NULL)?;
            doc.get_element_by_id("indicators")
                .ok_or(JsValue::NULL)?
                .append_child(&self.badge)?;
        }
        if pending == 0 {
            self.paused.set(false);
        }
        self.pending.set(pending);
        self.indicator()
    }

    fn close(&self) -> Result {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.jobs(0)?;
        self.phase.replace(Phase::Closed);
        self.panel.remove();
        self.panel.set_text_content(None);
        self.overlay.remove_attribute("data-busy")?;
        changes::close(&self.overlay)
    }

    fn click(self: &Rc<Self>, what: &str) -> Result {
        let mut state = self.phase.borrow_mut();
        match (what, &*state) {
            (
                "close",
                Phase::Selection(_) | Phase::Ready(_) | Phase::Diagnostic(_) | Phase::Message,
            ) => {
                drop(state);
                return self.close();
            }
            ("search", Phase::Closed)
            | ("request", Phase::Selection(_))
            | ("install", Phase::Ready(_))
            | ("copy", Phase::Diagnostic(_)) => {}
            _ => return Ok(()),
        }
        let previous = std::mem::replace(&mut *state, Phase::Busy);
        drop(state);
        self.generation.set(self.generation.get().wrapping_add(1));
        self.jobs(0)?;
        let app = self.clone();
        spawn_local(async move {
            let result = match previous {
                Phase::Closed => app.search().await,
                Phase::Selection(items) => app.build(&items).await,
                Phase::Ready(item) => app.install(item).await,
                Phase::Diagnostic(text) => app.copy(&text).await,
                _ => return,
            };
            if result.is_err() {
                let _ = app.jobs(0);
                let _ = app.message("failure", &app.t("failure"));
            }
        });
        Ok(())
    }

    async fn search(&self) -> Result {
        self.busy("searching", &self.current("search-info"))?;
        let server = self.server()?;
        let version = field(&self.firmware, "version")?;
        let local = field(&self.data, "revision")?;
        let target = field(&self.firmware, "target")?;
        let snapshot = version.ends_with("SNAPSHOT");
        let endpoint = if snapshot {
            if !model::segment(&version) || !model::path(&target) {
                return Err(JsValue::NULL);
            }
            format!("revision/{version}/{target}")
        } else {
            "overview".to_owned()
        };
        let url = format!("{server}/api/v1/{endpoint}");
        let reply = transport::api(&url, None).await;
        let Ok(meta) = reply
            .as_ref()
            .map_err(|_| JsValue::NULL)
            .and_then(transport::Reply::success)
        else {
            let detail = reply.map(|v| v.text).unwrap_or_default();
            return self.connection(&url, &detail);
        };
        let (latest, remote) = if snapshot {
            (vec![], Some(field(&meta, "revision")?))
        } else {
            (strings(meta.get("latest"))?, None)
        };
        let candidates =
            model::candidates(&version, &local, self.advanced(), latest, remote.as_deref())
                .ok_or(JsValue::NULL)?;
        if candidates.is_empty() {
            return self.message("none", &self.current("latest"));
        }
        self.choose(candidates)
    }
}

pub(super) fn activate(doc: &Document) -> Result {
    if let Some(template) = doc.get_element_by_id("upgrade-check") {
        return notice::activate(doc, template);
    }
    let Some(view) = doc.query_selector("#view[data-attended]")? else {
        return Ok(());
    };
    let context = Value(JSON::parse(&get(&view, "data-attended")?)?);
    let panel = doc.create_element("div")?;
    panel.set_class_name("modal attended");
    panel.set_attribute("role", "dialog")?;
    panel.set_attribute("aria-modal", "true")?;
    system::bind_packages(&panel)?;
    let template = doc
        .get_element_by_id("reconnect-status")
        .ok_or(JsValue::NULL)?;
    let fragment = doc.create_element("div")?;
    fragment.set_inner_html(&template.inner_html());
    let badge = child(&fragment, "span")?;
    badge.remove_attribute("id")?;
    let app = Rc::new(App {
        badge,
        pending: Cell::new(0),
        paused: Cell::new(false),
        data: context.get("data"),
        firmware: context.get("firmware"),
        labels: Value(JSON::parse(&get(&view, "data-labels")?)?),
        overlay: changes::overlay(doc)?,
        panel,
        view,
        phase: RefCell::new(Phase::Closed),
        generation: Cell::new(0),
    });
    // Bootstrap's original renderer creates a paragraph containing a
    // heading. Construct that DOM directly, outside HTML parser correction.
    let wrapper = doc.create_element("p")?;
    while let Some(node) = app.view.first_child() {
        wrapper.append_child(&node)?;
    }
    app.view.append_child(&wrapper)?;
    let poll = app.clone();
    listen(&app.badge, "click", move |_| {
        if poll.pending.get() != 0 {
            poll.paused.set(!poll.paused.get());
            let _ = poll.indicator();
        }
    })?;
    for root in [&app.view, &app.panel] {
        let ui = app.clone();
        listen(root, "click", move |e| {
            if let Some(el) = e.target().and_then(|t| t.dyn_into::<Element>().ok())
                && let Ok(Some(btn)) = el.closest("[data-asu]:not([disabled])")
                && let Some(which) = btn.get_attribute("data-asu")
            {
                let _ = ui.click(&which);
            }
        })?;
    }
    Ok(())
}
