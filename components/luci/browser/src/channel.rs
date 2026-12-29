//! Channel analysis uses the same authenticated JSON-RPC gateway as other
//! status pages. Each tab owns a separate local overlay and history.
mod display;
mod model;
mod observations;

use self::{
    display::{Grid, Table},
    model::{Band, History, Plot},
};
use crate::{
    html::escape,
    listen, post_as, sort,
    status::{self, Clock, Poll},
    tabs,
    value::Value,
};
use std::{
    cell::{Cell, RefCell},
    fmt::Write as _,
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, Window};

fn read(view: &Element, name: &str) -> Result<Value, JsValue> {
    let data = view.get_attribute(name).ok_or(JsValue::NULL)?;
    js_sys::JSON::parse(&data).map(Value)
}
fn find(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?.ok_or(JsValue::NULL)
}

fn call(id: usize, device: &str, method: &str) -> String {
    let quoted = Value(JsValue::from_str(device)).compact();
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"call","params":["00000000000000000000000000000000","iwinfo","{method}",{{"device":{quoted}}}]}}"#
    )
}

/// A batch of one scan, for the radio view.
pub(super) fn scan(device: &str) -> String {
    format!("[{}]", call(1, device, "scan"))
}

type Replies = Vec<Option<Value>>;
fn replies(code: u16, text: &str, count: usize) -> Option<Replies> {
    if code != 200 {
        return None;
    }
    let batch = Value(js_sys::JSON::parse(text).ok()?);
    if !batch.is_list() {
        return None;
    }
    let mut out = vec![None; count];
    let mut seen = vec![false; count];
    for item in batch.items() {
        let id = item.get("id").0.as_f64()?;
        if id.fract() != 0. || id < 1. || id > count as f64 {
            return None;
        }
        let index = id as usize - 1;
        if std::mem::replace(&mut seen[index], true) {
            return None;
        }
        let Some((status, result)) = item.get("result").pair() else {
            continue;
        };
        if status.0.as_f64() == Some(0.) {
            out[index] = Some(result)
        }
    }
    Some(out)
}

fn request(
    body: &str,
    count: usize,
    done: impl FnOnce(Option<Replies>) + 'static,
) -> Result<(), JsValue> {
    post_as(
        "/cgi-bin/luci/admin/ubus",
        "application/json",
        body,
        30_000,
        move |code, text| done(replies(code, &text, count)),
    )
}

struct Radio {
    device: String,
    band: u8,
}
struct Panel {
    device: String,
    own: bool,
    band: Band,
    grid: Grid,
    history: RefCell<History>,
    loaded: Cell<bool>,
    root: Element,
}
impl Panel {
    fn paint(&self, labels: &Table, results: &Value, info: &Value) -> Result<(), JsValue> {
        let own = if self.own {
            observations::local(info, &self.grid).map(Plot::new)
        } else {
            None
        };
        let mut history = self.history.borrow_mut();
        history.update(observations::observed(results, self.band, &self.grid));
        find(&self.root, "svg")?.set_inner_html(&self.grid.render(own.as_ref(), &history));
        find(&self.root, "table")?.set_inner_html(&labels.render(own.as_ref(), &history, true));
        sort::restore(&self.root)
    }
}

struct Page {
    panels: Vec<Panel>,
    labels: Table,
    active: Cell<usize>,
    view: Element,
    button: Element,
    poll: Rc<Poll>,
}

impl Page {
    fn busy(&self, on: bool) {
        if on {
            let _ = self.button.set_attribute("disabled", "");
            let _ = self.button.class_list().add_1("spinning");
        } else {
            let _ = self.button.remove_attribute("disabled");
            let _ = self.button.class_list().remove_1("spinning");
        }
    }

    fn refresh(self: &Rc<Self>, clock: Rc<Clock>, manual: bool) {
        let index = self.active.get();
        let Some(panel) = self.panels.get(index) else {
            return;
        };
        if status::applying(&self.view) || !self.poll.request(manual) {
            return;
        }
        if manual {
            self.busy(true)
        }
        let body = format!(
            "[{},{}]",
            call(1, &panel.device, "scan"),
            call(2, &panel.device, "info")
        );
        let page = self.clone();
        if request(&body, 2, move |answers| {
            if manual {
                page.busy(false)
            }
            if !page.poll.finish() || status::applying(&page.view) {
                return;
            }
            let panel = &page.panels[index];
            if let Some(data) = answers
                && let Some(rows) = data[0].as_ref()
            {
                let empty = Value(JsValue::UNDEFINED);
                if panel
                    .paint(&page.labels, rows, data[1].as_ref().unwrap_or(&empty))
                    .is_ok()
                    && !panel.loaded.replace(true)
                    && page.active.get() == index
                {
                    let _ = clock.set_active(false);
                }
            }
            // The user may have switched bands while one pair was pending.
            // Never display that pair on the new tab or strand its first load.
            if index != page.active.get()
                && clock.active()
                && !page.panels[page.active.get()].loaded.get()
            {
                page.refresh(clock, false);
            }
        })
        .is_err()
        {
            self.poll.finish();
            if manual {
                self.busy(false)
            }
        }
    }
}

fn mount(
    window: &Window,
    view: &Element,
    refresh: Element,
    poll: Rc<Poll>,
    devices: &[Radio],
    frequencies: &[Option<Value>],
) -> Result<(), JsValue> {
    let labels = Table::new(&read(view, "data-labels")?);
    let mut menu = String::new();
    let mut markup = String::new();
    let mut plans = Vec::new();
    for (i, radio) in devices.iter().enumerate() {
        let Some(freq) = frequencies[i].as_ref() else {
            continue;
        };
        for band in Band::ALL {
            let channels: Vec<_> = freq
                .get("results")
                .items()
                .filter(|item| item.get("band").number() == f64::from(band.number()))
                .filter_map(|item| {
                    let c = item.get("channel").0.as_f64()?;
                    (c.fract() == 0. && (1.0..=255.0).contains(&c)).then_some(c as i32)
                })
                .collect();
            if channels.is_empty() {
                continue;
            }
            let tag = format!("{}{}", escape(&radio.device), band.number());
            let title = format!("{} ({})", escape(&radio.device), band.name());
            let _ = write!(
                menu,
                r##"<li data-tab="{tag}"><a href="#">{title}</a></li>"##
            );
            let _ = write!(
                markup,
                r#"<div data-tab="{tag}" data-tab-title="{title}"><br><div class="channel-graph"><svg width="100%" height="100%" version="1.1" xmlns="http://www.w3.org/2000/svg"></svg></div><br><table class="table" data-sort-key="channel_{tag}"></table><br></div>"#
            );
            plans.push((radio, band, channels));
        }
    }
    let mut panels = Vec::new();
    let focus = Cell::new(0);
    if !plans.is_empty() {
        let holder = find(view, "#channel-panels")?;
        holder.set_inner_html(&format!(
            r#"<ul class="cbi-tabmenu">{menu}</ul><div data-initialized="true">{markup}</div>"#
        ));
        tabs::attach(window, view.clone())?;
        let nodes = holder.query_selector_all("div[data-tab]")?;
        for (i, (radio, band, channels)) in plans.into_iter().enumerate() {
            let root = nodes
                .item(i as u32)
                .ok_or(JsValue::NULL)?
                .dyn_into::<Element>()?;
            if root.get_attribute("data-tab-active").as_deref() == Some("true") {
                focus.set(i)
            }
            let graph = find(&root, ".channel-graph")?.dyn_into::<HtmlElement>()?;
            let grid = Grid::build(
                band,
                &channels,
                graph.offset_width() - 2,
                graph.offset_height() - 2,
            );
            let history = History::default();
            find(&root, "svg")?.set_inner_html(&grid.render(None, &history));
            find(&root, "table")?.set_inner_html(&labels.render(None, &history, false));
            panels.push(Panel {
                device: radio.device.clone(),
                own: radio.band == band.number(),
                band,
                grid,
                root,
                history: RefCell::new(history),
                loaded: Cell::new(false),
            });
        }
    }
    let button = find(view, "button.cbi-button-edit")?;
    button.remove_attribute("disabled")?;
    if panels.is_empty() {
        // No target for scan/info or its interval. A user retry must discover
        // the available frequencies again, including after a radio comes up.
        refresh.set_attribute("hidden", "")?;
        let note = find(view, "#channel-panels [role=status]")?;
        let key = if devices.is_empty() {
            "data-empty"
        } else {
            "data-unavailable"
        };
        note.set_text_content(note.get_attribute(key).as_deref());
        note.remove_attribute("aria-busy")?;
        let location = window.location();
        let owner = view.clone();
        return listen(&button, "click", move |_| {
            if !status::applying(&owner) {
                let _ = location.reload();
            }
        });
    }
    refresh.remove_attribute("hidden")?;
    let page = Rc::new(Page {
        panels,
        labels,
        active: focus,
        view: view.clone(),
        button: button.clone(),
        poll: poll.clone(),
    });
    // Initial activation occurs before registering the tab listener. The
    // original page waits for the first five-second tick, not an eager call.
    let periodic = page.clone();
    let clock = status::schedule(window, refresh, poll, 5000, move |clock| {
        periodic.refresh(clock, false)
    })?;
    for (i, panel) in page.panels.iter().enumerate() {
        let target = page.clone();
        let timer = clock.clone();
        listen(&panel.root, "cbi-tab-active", move |_| {
            target.active.set(i);
            if !target.panels[i].loaded.get() {
                let _ = timer.set_active(true);
            }
        })?;
    }
    listen(&button, "click", move |_| page.refresh(clock.clone(), true))
}

pub(super) fn attach(
    window: &Window,
    view: &Element,
    refresh: Element,
    poll: Rc<Poll>,
) -> Result<(), JsValue> {
    refresh.set_attribute("hidden", "")?;
    find(view, "button.cbi-button-edit")?.set_attribute("disabled", "")?;
    let devices: Rc<Vec<_>> = Rc::new(
        read(view, "data-channel")?
            .items()
            .filter_map(|row| {
                Some(Radio {
                    device: row.get("device").0.as_string()?,
                    band: row.get("band").number() as u8,
                })
            })
            .collect(),
    );
    if devices.is_empty() {
        return mount(window, view, refresh, poll, &devices, &[]);
    }
    let window = window.clone();
    let view = view.clone();
    let pending = Rc::new(Cell::new(devices.len().div_ceil(128)));
    let all = Rc::new(RefCell::new(vec![None; devices.len()]));
    let accept = {
        let models = devices.clone();
        move |offset: usize, group: Option<Replies>| {
            if let Some(items) = group {
                all.borrow_mut()[offset..offset + items.len()].clone_from_slice(&items)
            }
            pending.set(pending.get() - 1);
            if pending.get() == 0 {
                let _ = mount(
                    &window,
                    &view,
                    refresh.clone(),
                    poll.clone(),
                    &models,
                    &all.borrow(),
                );
            }
        }
    };
    for (part, chunk) in devices.chunks(128).enumerate() {
        let calls: Vec<_> = chunk
            .iter()
            .enumerate()
            .map(|(i, radio)| call(i + 1, &radio.device, "freqlist"))
            .collect();
        let receive = accept.clone();
        if request(
            &format!("[{}]", calls.join(",")),
            chunk.len(),
            move |items| receive(part * 128, items),
        )
        .is_err()
        {
            accept(part * 128, None)
        }
    }
    Ok(())
}
