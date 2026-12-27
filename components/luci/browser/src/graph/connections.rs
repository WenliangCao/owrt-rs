//! One read transaction owns the table, lookup queue and graph samples.
//! Draw the current row names before learning names for the next refresh.
//! No address is submitted for reverse lookup until the user opts in.
mod detail;
mod flow;
use super::{Screen, display, find};
use crate::{listen, post_as, sort};
use flow::{Flow, Names, field};
use js_sys::{Array, JSON};
use std::{
    cell::{Cell, RefCell},
    cmp::Reverse,
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement};

pub(super) struct Table {
    view: Element,
    body: Element,
    headers: Element,
    toggle: HtmlElement,
    filter: RefCell<String>,
    enabled: Cell<bool>,
    names: RefCell<Names>,
}

impl Table {
    pub(super) fn attach(view: &Element) -> Result<Rc<Self>, JsValue> {
        let body = find(view, "#connections tbody")?;
        let table = Rc::new(Self {
            view: view.clone(),
            headers: find(&body, ".table-titles")?,
            body,
            toggle: find(view, ".toggle-lookups")?.dyn_into()?,
            filter: RefCell::new(String::new()),
            enabled: Cell::new(false),
            names: RefCell::new(Names::default()),
        });
        let state = table.clone();
        listen(&table.toggle, "click", move |_| {
            if state.enabled.replace(!state.enabled.get()) {
                state.ready();
            } else {
                let _ = state.toggle.class_list().add_1("spinning");
                let _ = state.toggle.set_attribute("disabled", "");
            }
            let _ = state.toggle.blur();
        })?;
        let state = table.clone();
        listen(
            &find(view, "#filter-connections")?.into(),
            "keyup",
            move |ev| {
                if let Some(target) = ev.target() {
                    *state.filter.borrow_mut() = field(target.as_ref(), "value")
                        .as_string()
                        .unwrap_or_default();
                }
            },
        )?;
        detail::attach(&table)?;
        Ok(table)
    }

    fn ready(&self) {
        let attr = if self.enabled.get() {
            "data-disable"
        } else {
            "data-enable"
        };
        self.toggle
            .set_text_content(self.toggle.get_attribute(attr).as_deref());
        let _ = self.toggle.class_list().remove_1("spinning");
        let _ = self.toggle.remove_attribute("disabled");
    }

    fn render(&self, flows: &[Flow], failed: bool) -> Result<(), JsValue> {
        let doc = self.body.owner_document().ok_or(JsValue::NULL)?;
        let table = self.body.parent_element().ok_or(JsValue::NULL)?;
        let packets = table.get_attribute("data-packets").ok_or(JsValue::NULL)?;
        let mut headings = Vec::new();
        for i in 0..self.headers.children().length() {
            let heading = self.headers.children().item(i).ok_or(JsValue::NULL)?;
            let class = heading.class_name().replacen("th ", "td ", 1);
            let text = heading.text_content().unwrap_or_default();
            headings.push((heading, class, text));
        }
        let names = self.names.borrow();
        let filter = self.filter.borrow();
        let focused = doc.active_element().filter(|e| self.body.contains(Some(e)));
        let key = focused.as_ref().and_then(|e| e.get_attribute("data-flow"));
        let mut restore = None;
        let rows = Array::of1(self.headers.as_ref());
        for flow in flows {
            let Some(columns) = flow.columns(self.enabled.get().then_some(&names), &filter) else {
                continue;
            };
            let row = doc.create_element("tr")?;
            let id = flow.identity();
            if key.as_ref() == Some(&id) {
                restore = Some(row.clone());
            }
            row.set_attribute("data-flow", &id)?;
            row.set_attribute("data-packets", &flow.packets.to_string())?;
            row.set_attribute("aria-haspopup", "dialog")?;
            row.set_attribute("tabindex", "0")?;
            row.set_class_name(if rows.length() % 2 == 1 {
                "tr cbi-rowstyle-1"
            } else {
                "tr cbi-rowstyle-2"
            });
            let amount = format!(
                "{}B ({} {packets})",
                display::binary(flow.bytes as f64),
                flow.packets
            );
            for ((_, class, title), text) in headings.iter().zip(columns.iter().chain([&amount])) {
                let cell = doc.create_element("td")?;
                cell.set_class_name(class);
                cell.set_attribute("data-title", title)?;
                cell.set_text_content(Some(text));
                row.append_child(&cell)?;
            }
            row.last_element_child()
                .ok_or(JsValue::NULL)?
                .set_attribute("data-value", &flow.bytes.to_string())?;
            rows.push(&row);
        }
        let empty = rows.length() == 1;
        for (header, _, _) in headings {
            if empty {
                header.remove_attribute("data-sortable-row")?;
                header.remove_attribute("data-sort-direction")?;
                header.remove_attribute("tabindex")?;
            } else {
                header.set_attribute("data-sortable-row", "true")?;
                header.set_attribute("tabindex", "0")?;
            }
        }
        if empty {
            let row = doc.create_element("tr")?;
            row.set_class_name("tr placeholder");
            let cell = doc.create_element("td")?;
            cell.set_class_name("td");
            cell.set_attribute("colspan", &self.headers.children().length().to_string())?;
            let label = doc.create_element("em")?;
            let message = if failed { "data-error" } else { "data-empty" };
            label.set_text_content(table.get_attribute(message).as_deref());
            cell.append_child(&label)?;
            row.append_child(&cell)?;
            rows.push(&row);
        }
        self.body.replace_children_with_node(&rows);
        sort::restore(&self.view)?;
        detail::announce_sort(&self.headers)?;
        if key.is_some() {
            detail::restore(&self.view, restore)?;
        } else if let Some(th) = focused.filter(|e| e.has_attribute("data-sortable-row")) {
            th.dyn_into::<HtmlElement>()?.focus()?;
        }
        Ok(())
    }

    pub(super) fn refresh(
        self: &Rc<Self>,
        screen: Rc<Screen>,
        stats: Option<Array>,
        list: Option<Array>,
    ) {
        let Some(list) = list else {
            let _ = self.render(&[], true);
            return screen.finish(&[stats]);
        };
        let mut flows: Vec<_> = list.iter().filter_map(Flow::read).collect();
        flows.sort_by_key(|f| Reverse(f.bytes));
        let frame = Rc::new(Frame {
            screen,
            table: self.clone(),
            stats,
            flows,
            queue: RefCell::new(Vec::new()),
        });
        if self.enabled.get() && self.names.borrow().need_services() {
            frame.ask(Source::Services);
        } else {
            frame.show();
        }
    }
}

#[derive(Clone, Copy)]
enum Source {
    Services,
    Leases,
    Reverse,
    Hints,
    Devices,
}

struct Frame {
    screen: Rc<Screen>,
    table: Rc<Table>,
    stats: Option<Array>,
    flows: Vec<Flow>,
    queue: RefCell<Vec<String>>,
}

impl Frame {
    fn show(self: &Rc<Self>) {
        let _ = self.table.render(&self.flows, false);
        if self.table.enabled.get() {
            *self.queue.borrow_mut() = self.table.names.borrow_mut().queue(&self.flows);
            if !self.queue.borrow().is_empty() {
                return self.ask(Source::Leases);
            }
        }
        // Enabling a lookup enters the pending state until a non-empty
        // lookup completes, even for an empty or entirely cached table.
        self.screen.finish(std::slice::from_ref(&self.stats));
    }

    fn finish(&self) {
        if self.screen.poll.receiving() {
            self.table.ready();
        }
        self.screen.finish(std::slice::from_ref(&self.stats));
    }

    fn ask(self: &Rc<Self>, source: Source) {
        if !self.table.enabled.get()
            || (!matches!(source, Source::Services) && self.queue.borrow().is_empty())
        {
            return self.finish();
        }
        let (object, method, args) = match source {
            Source::Services => ("file", "read", r#"{"path":"/etc/services"}"#.to_owned()),
            Source::Leases => ("luci-rpc", "getDHCPLeases", "{}".to_owned()),
            Source::Reverse => {
                // Only valid IP literals, never names from a prior reply.
                let addrs: Array = self
                    .queue
                    .borrow()
                    .iter()
                    .map(|a| JsValue::from_str(a))
                    .collect();
                let Some(json) = JSON::stringify(&addrs).ok().and_then(|v| v.as_string()) else {
                    return self.finish();
                };
                (
                    "network.rrdns",
                    "lookup",
                    format!(r#"{{"addrs":{json},"timeout":5000,"limit":1000}}"#),
                )
            }
            Source::Hints => ("luci-rpc", "getHostHints", "{}".to_owned()),
            Source::Devices => ("luci-rpc", "getNetworkDevices", "{}".to_owned()),
        };
        let body = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"call","params":["00000000000000000000000000000000","{object}","{method}",{args}]}}"#
        );
        let frame = self.clone();
        if post_as(
            "/cgi-bin/luci/admin/ubus",
            "application/json",
            &body,
            10000,
            move |code, text| {
                let data = if code == 200 { reply(&text) } else { None };
                frame.receive(source, data);
            },
        )
        .is_err()
        {
            self.receive(source, None);
        }
    }

    fn receive(self: &Rc<Self>, source: Source, data: Option<JsValue>) {
        if !self.screen.poll.receiving() || !self.table.enabled.get() {
            return self.finish();
        }
        let data = data.unwrap_or(JsValue::UNDEFINED);
        let mut names = self.table.names.borrow_mut();
        let next = match source {
            Source::Services => {
                if let Some(text) = field(&data, "data").as_string() {
                    names.services(&text)
                }
                drop(names);
                return self.show();
            }
            Source::Leases => {
                names.leases(&data);
                Source::Reverse
            }
            Source::Reverse => {
                names.reverse(&data);
                if names.need_hints() {
                    Source::Hints
                } else {
                    Source::Devices
                }
            }
            Source::Hints => {
                names.hints(&data);
                Source::Devices
            }
            Source::Devices => {
                names.interfaces(&data);
                names.miss(&self.queue.borrow());
                drop(names);
                return self.finish();
            }
        };
        names.prune(&mut self.queue.borrow_mut());
        drop(names);
        self.ask(next);
    }
}

fn reply(text: &str) -> Option<JsValue> {
    let data = JSON::parse(text).ok()?;
    if field(&data, "id").as_f64() != Some(1.0) {
        return None;
    }
    let result = field(&data, "result").dyn_into::<Array>().ok()?;
    (result.get(0).as_f64() == Some(0.0)).then(|| result.get(1))
}
