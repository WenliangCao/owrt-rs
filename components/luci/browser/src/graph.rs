//! One sample cursor per displayed interface. Wireless signal and bitrate
//! are projections of the same call. No radio credentials cross this API.
mod connections;
mod display;
mod window;

use crate::{post_as, sort, status::Poll, tabs};
use js_sys::{Array, Reflect};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, HtmlElement, HtmlTemplateElement};
use window::{History, Mode, STEP};

fn find(scope: &Element, selector: &str) -> Result<Element, JsValue> {
    scope.query_selector(selector)?.ok_or(JsValue::NULL)
}

fn panels(doc: &Document, view: &Element, mode: Mode) -> Result<Vec<Element>, JsValue> {
    if matches!(mode, Mode::Load | Mode::Conntrack) {
        return Ok(vec![view.clone()]);
    }
    let Some(menu) = view.query_selector(".cbi-tabmenu")? else {
        return Ok(Vec::new());
    };
    let pane = menu.next_element_sibling().ok_or(JsValue::NULL)?;
    let template = find(view, "template")?
        .dyn_into::<HtmlTemplateElement>()?
        .content()
        .first_element_child()
        .ok_or(JsValue::NULL)?;
    let mut tabs = Vec::new();
    for i in 0..menu.children().length() {
        let tab = menu.children().item(i).ok_or(JsValue::NULL)?;
        let radio = tab.get_attribute("data-radio").as_deref() == Some("true");
        let name = tab.get_attribute("data-tab").ok_or(JsValue::NULL)?;
        tabs.push((radio, JsValue::from_str(&name), tab));
    }
    if mode == Mode::Interface {
        let compare = sort::numeric_order()?;
        tabs.sort_by(|(r, a, _), (s, b, _)| r.cmp(s).then_with(|| compare(a, b)));
    }
    pane.set_attribute("data-initialized", "true")?;
    let mut result = Vec::new();
    for (_, _, tab) in tabs {
        let panel = template.clone_node_with_deep(true)?.dyn_into::<Element>()?;
        panel.set_attribute(
            "data-tab",
            &tab.get_attribute("data-tab").ok_or(JsValue::NULL)?,
        )?;
        panel.set_attribute("data-tab-title", &tab.text_content().unwrap_or_default())?;
        menu.append_child(&tab)?;
        pane.append_child(&panel)?;
        result.push(panel);
    }
    tabs::attach(&doc.default_view().ok_or(JsValue::NULL)?, view.clone())?;
    Ok(result)
}

fn requests(mode: Mode, panels: &[Element]) -> Result<Vec<String>, JsValue> {
    let method = match mode {
        Mode::Load => "load",
        Mode::Conntrack => "conntrack",
        Mode::Interface => "interface",
        Mode::Wireless => "wireless",
    };
    let mut calls = Vec::new();
    for (i, panel) in panels.iter().enumerate() {
        let device = if matches!(mode, Mode::Load | Mode::Conntrack) {
            String::new()
        } else {
            let name = panel.get_attribute("data-tab").ok_or(JsValue::NULL)?;
            let encoded = js_sys::JSON::stringify(&name.into())?
                .as_string()
                .ok_or(JsValue::NULL)?;
            format!(r#","device":{encoded}"#)
        };
        let id = i + 1;
        calls.push(format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"call","params":["00000000000000000000000000000000","luci","getRealtimeStats",{{"mode":"{method}"{device}}}]}}"#));
    }
    if mode == Mode::Conntrack {
        calls.push(r#"{"jsonrpc":"2.0","id":2,"method":"call","params":["00000000000000000000000000000000","luci","getConntrackList",{}]}"#.into());
    }
    // The gateway caps requests at 128 entries and replies at 4 MiB.
    if mode == Mode::Load {
        return Ok(calls);
    }
    Ok(calls
        .chunks(64)
        .map(|group| format!("[{}]", group.join(",")))
        .collect())
}

fn decode(reply: JsValue) -> Option<(usize, Array)> {
    let id = Reflect::get(&reply, &"id".into()).ok()?.as_f64()?;
    if id.fract() != 0.0 || id < 1.0 {
        return None;
    }
    let status: Array = Reflect::get(&reply, &"result".into())
        .ok()?
        .dyn_into()
        .ok()?;
    if status.get(0).as_f64() != Some(0.0) {
        return None;
    }
    let rows = Reflect::get(&status.get(1), &"result".into())
        .ok()?
        .dyn_into()
        .ok()?;
    Some((id as usize - 1, rows))
}

fn numbers(row: JsValue) -> Option<[f64; 4]> {
    let a: Array = row.dyn_into().ok()?;
    Some([
        a.get(0).as_f64()?,
        a.get(1).as_f64()?,
        a.get(2).as_f64()?,
        a.get(3).as_f64()?,
    ])
}

struct Screen {
    mode: Mode,
    poll: Rc<Poll>,
    bodies: Vec<String>,
    connections: Option<Rc<connections::Table>>,
    plots: RefCell<Vec<(Element, History)>>,
}

impl Screen {
    fn finish(&self, data: &[Option<Array>]) {
        if !self.poll.finish() {
            return;
        }
        for ((root, series), rows) in self.plots.borrow_mut().iter_mut().zip(data) {
            if let Some(rows) = rows {
                series.ingest(self.mode, rows.iter().filter_map(numbers));
            }
            let _ = display::draw(root, self.mode, series);
        }
    }

    fn tick(self: &Rc<Self>) {
        if self.bodies.is_empty() || !self.poll.request(false) {
            return;
        }
        let remaining = Cell::new(self.bodies.len());
        let responses = RefCell::new(vec![
            None;
            self.plots.borrow().len()
                + usize::from(self.connections.is_some())
        ]);
        let screen = self.clone();
        let accept = Rc::new(move |code: u16, text: String| {
            let mut data = responses.borrow_mut();
            if code == 200
                && let Ok(reply) = js_sys::JSON::parse(&text)
            {
                let batch = if Array::is_array(&reply) {
                    Array::from(&reply)
                } else {
                    Array::of1(&reply)
                };
                for (index, rows) in batch.iter().filter_map(decode) {
                    if let Some(slot) = data.get_mut(index) {
                        *slot = Some(rows);
                    }
                }
            }
            remaining.set(remaining.get() - 1);
            if remaining.get() == 0 {
                if let Some(table) = &screen.connections
                    && screen.poll.receiving()
                {
                    table.refresh(screen.clone(), data[0].take(), data[1].take());
                } else {
                    screen.finish(&data);
                }
            }
        });
        for body in &self.bodies {
            let received = accept.clone();
            if post_as(
                "/cgi-bin/luci/admin/ubus",
                "application/json",
                body,
                10000,
                move |code, text| received(code, text),
            )
            .is_err()
            {
                accept(0, String::new());
            }
        }
    }
}

pub(super) fn attach(
    doc: &Document,
    view: &Element,
    poll: Rc<Poll>,
) -> Result<impl FnMut() + use<>, JsValue> {
    let mode = match view.get_attribute("data-graph").as_deref() {
        Some("load") => Mode::Load,
        Some("conntrack") => Mode::Conntrack,
        Some("interface") => Mode::Interface,
        Some("wireless") => Mode::Wireless,
        _ => return Err(JsValue::NULL),
    };
    let width = view
        .dyn_ref::<HtmlElement>()
        .ok_or(JsValue::NULL)?
        .offset_width()
        .saturating_sub(2)
        .max(1) as usize;
    let caption = view
        .get_attribute("data-window")
        .ok_or(JsValue::NULL)?
        .replacen("%d", &(width / (STEP * 60)).to_string(), 1)
        .replacen("%d", "3", 1);
    let panels = panels(doc, view, mode)?;
    let bodies = requests(mode, &panels)?;
    let mut plots = Vec::new();
    for root in panels {
        display::initialize(doc, &root, width, &caption)?;
        plots.push((root, History::new(width)));
    }
    let connections = (mode == Mode::Conntrack)
        .then(|| connections::Table::attach(view))
        .transpose()?;
    let screen = Rc::new(Screen {
        connections,
        mode,
        poll,
        bodies,
        plots: RefCell::new(plots),
    });
    Ok(move || screen.tick())
}
