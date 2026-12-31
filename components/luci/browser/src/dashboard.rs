use crate::{listen, value::Value};
use js_sys::JSON;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, HtmlInputElement, Window, XmlHttpRequest};

mod view;

const POLL: i32 = 3000;
const LINKS_INTERVAL: f64 = 12_000.;
const SAMPLES: usize = 18;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Meter {
    at: f64,
    left: u64,
    right: u64,
}

fn difference(previous: Meter, current: Meter) -> Option<(u64, u64, f64)> {
    let seconds = current.at - previous.at;
    if !(0.5..=30.).contains(&seconds) {
        return None;
    }
    Some((
        current.left.checked_sub(previous.left)?,
        current.right.checked_sub(previous.right)?,
        seconds,
    ))
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key).0.as_f64().filter(|n| n.is_finite())
}

fn text(value: &Value, key: &str) -> String {
    value.get(key).0.as_string().unwrap_or_default()
}

fn meter(row: &Value, at: Option<f64>, left: &str, right: &str) -> Option<Meter> {
    Some(Meter {
        at: at?,
        left: text(row, left).parse().ok()?,
        right: text(row, right).parse().ok()?,
    })
}

fn remember<T>(queue: &mut VecDeque<T>, value: T) {
    if queue.len() == SAMPLES {
        queue.pop_front();
    }
    queue.push_back(value);
}

struct State {
    live: Value,
    links: Value,
    traffic: Option<(Link, Meter)>,
    processor: Option<Meter>,
    rates: VecDeque<Option<(f64, f64)>>,
    cpu: VecDeque<Option<f64>>,
    last_links: f64,
    selected_port: String,
    selected_node: String,
    ports_html: String,
    paused: bool,
    pending: bool,
    generation: u32,
    failure: bool,
}

#[derive(PartialEq)]
struct Link {
    device: String,
    mac: String,
    ifindex: Option<f64>,
}

impl State {
    fn new() -> Self {
        let empty = Value(JsValue::NULL);
        Self {
            live: empty.clone(),
            links: empty,
            traffic: None,
            processor: None,
            rates: VecDeque::new(),
            cpu: VecDeque::new(),
            last_links: 0.,
            selected_port: String::new(),
            selected_node: String::new(),
            ports_html: String::new(),
            paused: false,
            pending: false,
            generation: 0,
            failure: false,
        }
    }

    fn ingest(&mut self, live: Value) {
        let at = number(&live, "at");
        let traffic = live.get("traffic");
        let identity = Link {
            device: text(&traffic, "device"),
            mac: text(&traffic, "mac"),
            ifindex: number(&traffic, "ifindex"),
        };
        let next = meter(&traffic, at, "rx", "tx");
        if let Some((old, before)) = &self.traffic {
            if old != &identity || at.is_some_and(|at| at < before.at) {
                self.rates.clear();
            } else if let Some((rx, tx, seconds)) =
                next.and_then(|after| difference(*before, after))
            {
                remember(
                    &mut self.rates,
                    Some((rx as f64 / seconds, tx as f64 / seconds)),
                );
            } else {
                remember(&mut self.rates, None);
            }
        } else if !self.rates.is_empty() {
            self.rates.clear();
        }
        self.traffic = next.map(|next| (identity, next));
        let cpu = meter(&live.get("cpu"), at, "busy", "total");
        if let Some(before) = self.processor {
            if at.is_some_and(|at| at < before.at) {
                self.cpu.clear();
            } else {
                let value = cpu
                    .and_then(|after| difference(before, after))
                    .filter(|(busy, total, _)| *total > 0 && busy <= total)
                    .map(|(busy, total, _)| 100. * busy as f64 / total as f64);
                remember(&mut self.cpu, value);
            }
        }
        self.processor = cpu;
        self.live = live;
    }
}

struct Dashboard {
    doc: Document,
    root: Element,
    zh: bool,
    state: RefCell<State>,
}

impl Dashboard {
    fn label<'a>(&self, en: &'a str, zh: &'a str) -> &'a str {
        if self.zh { zh } else { en }
    }

    fn element(&self, id: &str) -> Result<Element, JsValue> {
        self.doc.get_element_by_id(id).ok_or(JsValue::NULL)
    }

    fn lights(&self) -> Result<(), JsValue> {
        let state = self.state.borrow();
        let live = self.element("lx-live")?;
        let label = live
            .get_attribute(if state.paused {
                "data-resume"
            } else {
                "data-pause"
            })
            .unwrap_or_default();
        live.set_attribute("title", &label)?;
        live.set_attribute("aria-label", &label)?;
        live.set_attribute("aria-pressed", if state.paused { "true" } else { "false" })?;
        let flag = if state.failure {
            "data-error"
        } else if state.paused {
            "data-off"
        } else {
            "data-on"
        };
        live.set_text_content(live.get_attribute(flag).as_deref());
        live.set_class_name(if state.failure {
            "lx-pill warm"
        } else if state.paused {
            "lx-pill"
        } else {
            "lx-pill good"
        });
        self.element("lx-refresh")?
            .toggle_attribute_with_force("data-pending", state.pending)?;
        Ok(())
    }

    fn update(self: &Rc<Self>, manual: bool) {
        let mut state = self.state.borrow_mut();
        if self.doc.hidden() || state.pending || state.paused && !manual {
            return;
        }
        state.pending = true;
        let generation = state.generation;
        let links = manual || js_sys::Date::now() - state.last_links >= LINKS_INTERVAL;
        drop(state);
        let _ = self.lights();
        let target = self.clone();
        if request("live", move |reply| {
            if !target.current(generation) {
                return;
            }
            let Some(reply) = reply else {
                target.done(false);
                return;
            };
            target.state.borrow_mut().ingest(reply);
            let _ = target.heroes();
            let _ = target.ports();
            if links {
                let app = target.clone();
                if request("links", move |reply| {
                    if !app.current(generation) {
                        return;
                    }
                    if let Some(reply) = reply {
                        {
                            let mut state = app.state.borrow_mut();
                            state.links = reply;
                            state.last_links = js_sys::Date::now();
                        }
                        let _ = app.render();
                        app.done(true);
                    } else {
                        app.done(false);
                    }
                })
                .is_err()
                {
                    target.done(false);
                }
            } else {
                target.done(true);
            }
        })
        .is_err()
        {
            self.done(false);
        }
    }

    fn current(&self, generation: u32) -> bool {
        if self.state.borrow().generation == generation && !self.doc.hidden() {
            return true;
        }
        self.state.borrow_mut().pending = false;
        let _ = self.lights();
        false
    }

    fn done(&self, ok: bool) {
        let mut state = self.state.borrow_mut();
        state.pending = false;
        state.failure = !ok;
        drop(state);
        let _ = self.lights();
    }

    fn render(&self) -> Result<(), JsValue> {
        self.heroes()?;
        self.network()?;
        self.topology()?;
        self.ports()?;
        self.clients()
    }

    fn toggle(self: &Rc<Self>) {
        let mut state = self.state.borrow_mut();
        state.paused = !state.paused;
        state.generation = state.generation.wrapping_add(1);
        let paused = state.paused;
        drop(state);
        let _ = self.lights();
        if !paused {
            self.update(false);
        }
    }
}

fn request(mode: &'static str, done: impl FnOnce(Option<Value>) + 'static) -> Result<(), JsValue> {
    let xhr = XmlHttpRequest::new()?;
    xhr.open(
        "GET",
        &format!("/cgi-bin/luci/admin/status/overview?dashboard={mode}"),
    )?;
    xhr.set_timeout(10_000);
    let wire = xhr.clone();
    let callback = Closure::<dyn FnMut(web_sys::Event)>::once(move |_| {
        let status = wire.status().unwrap_or_default();
        if status == 403
            && let Some(window) = web_sys::window()
        {
            let _ = window.location().reload();
        }
        let data = (status == 200)
            .then(|| wire.response_text().ok().flatten())
            .flatten()
            .and_then(|body| JSON::parse(&body).ok())
            .map(Value)
            .filter(Value::is_map);
        done(data);
    });
    xhr.set_onloadend(Some(callback.as_ref().unchecked_ref()));
    xhr.send()?;
    let _ = callback.into_js_value();
    Ok(())
}

pub(super) fn install(window: &Window, doc: &Document) -> Result<(), JsValue> {
    let Some(root) = doc.get_element_by_id("lx-dashboard") else {
        return Ok(());
    };
    let zh = doc
        .document_element()
        .and_then(|el| el.get_attribute("lang"))
        .is_some_and(|lang| lang.starts_with("zh"));
    let app = Rc::new(Dashboard {
        doc: doc.clone(),
        root,
        zh,
        state: RefCell::new(State::new()),
    });
    if let Some(initial) = doc
        .get_element_by_id("lx-initial")
        .and_then(|node| node.text_content())
        .and_then(|text| JSON::parse(&text).ok())
        .map(Value)
    {
        let mut state = app.state.borrow_mut();
        state.links = initial.get("links");
        state.ingest(initial.get("live"));
        state.last_links = js_sys::Date::now();
    }
    app.render()?;
    let on = app.clone();
    listen(app.element("lx-live")?.as_ref(), "click", move |_| {
        on.toggle()
    })?;
    let on = app.clone();
    listen(app.element("lx-refresh")?.as_ref(), "click", move |_| {
        on.update(true)
    })?;
    let on = app.clone();
    let field = app
        .element("lx-client-search")?
        .dyn_into::<HtmlInputElement>()?;
    listen(&field, "input", move |_| {
        let _ = on.filter();
    })?;
    let on = app.clone();
    listen(&app.root, "click", move |event| {
        if let Some(target) = event
            .target()
            .and_then(|node| node.dyn_into::<Element>().ok())
        {
            if let Ok(Some(button)) = target.closest("[data-port]") {
                on.state.borrow_mut().selected_port =
                    button.get_attribute("data-port").unwrap_or_default();
                let _ = on.ports();
            } else if let Ok(Some(button)) = target.closest("[data-node]") {
                on.state.borrow_mut().selected_node =
                    button.get_attribute("data-node").unwrap_or_default();
                let _ = on.topology();
            }
        }
    })?;
    let on = app.clone();
    listen(doc, "visibilitychange", move |_| {
        if on.doc.hidden() {
            let mut state = on.state.borrow_mut();
            state.generation = state.generation.wrapping_add(1);
        } else {
            on.update(false);
        }
    })?;
    let timer = Closure::<dyn FnMut()>::new(move || app.update(false));
    window.set_interval_with_callback_and_timeout_and_arguments_0(
        timer.as_ref().unchecked_ref(),
        POLL,
    )?;
    let _ = timer.into_js_value();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicated_backwards_and_reset_samples() {
        let before = Meter {
            at: 20.0,
            left: 100,
            right: 200,
        };
        assert_eq!(
            difference(
                before,
                Meter {
                    at: 22.5,
                    left: 125,
                    right: 250
                }
            ),
            Some((25, 50, 2.5))
        );
        for after in [
            before,
            Meter { at: 19., ..before },
            Meter { at: 52., ..before },
            Meter {
                at: 25.,
                left: 10,
                ..before
            },
        ] {
            assert_eq!(difference(before, after), None);
        }
    }
}
