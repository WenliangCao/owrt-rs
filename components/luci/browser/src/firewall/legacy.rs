//! One independent dump per family/table. Only successful reads replace a
//! section. A late response cannot cross a pause/resume or trigger a write.
mod display;
mod parse;

use self::display::{RAW, counter, render};
use super::{format::Labels, settings};
use crate::{
    listen, post, sort,
    status::{Poll, applying},
    tabs,
};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, Window};

const TABLES: [&str; 4] = ["Filter", "NAT", "Mangle", "Raw"];

struct Page {
    view: Element,
    path: &'static str,
    token: String,
    labels: Labels,
    panels: Vec<Element>,
    missing_v4: bool,
    poll: Rc<Poll>,
    pending: Cell<usize>,
    hide: Cell<bool>,
    raw: Cell<bool>,
}

fn flash(element: &Element) -> Result<(), JsValue> {
    element.class_list().remove_1("flash")?;
    let _ = element.client_width();
    element.class_list().add_1("flash")
}

fn jump(link: &Element) -> Result<(), JsValue> {
    let table = link
        .closest("[data-table]")?
        .and_then(|e| e.get_attribute("data-table"))
        .ok_or(JsValue::NULL)?;
    let name = link.text_content().unwrap_or_default();
    let tag = format!("rule_{}_{name}", table.to_ascii_lowercase());
    let Some(title) = link
        .owner_document()
        .and_then(|d| d.get_element_by_id(&tag))
    else {
        return Ok(());
    };
    title.scroll_into_view();
    flash(&title)?;
    if let Some(index) = link
        .get_attribute("data-num")
        .and_then(|s| s.parse::<u32>().ok())
        && let Some(table) = title.next_element_sibling()
        && let Some(row) = table.query_selector_all("tr")?.item(index)
        && let Ok(row) = row.dyn_into::<Element>()
    {
        flash(&row)?
    }
    Ok(())
}

impl Page {
    fn replace(&self, panel: usize, order: usize, body: &str) -> Result<(), JsValue> {
        let family = if panel == 0 { "ipv4" } else { "ipv6" };
        let title = TABLES[order];
        let pane = &self.panels[panel];
        let id = format!("{family}-{title}");
        let html = render(
            &self.labels,
            &id,
            title,
            body,
            self.raw.get(),
            self.hide.get(),
        );
        let found = pane.query_selector(&format!(r#"[data-table="{id}"]"#))?;
        if html.is_empty() {
            if let Some(items) = found.and_then(|e| e.last_element_child()) {
                items.set_text_content(None)
            }
            return Ok(());
        }
        let section = if let Some(found) = found {
            found
        } else {
            let block = pane
                .owner_document()
                .ok_or(JsValue::NULL)?
                .create_element("div")?;
            block.set_class_name("cbi-section");
            block.set_attribute("data-table", &id)?;
            block.set_attribute("data-order", &order.to_string())?;
            if let Some(spinner) = pane.query_selector("p")? {
                spinner.remove()
            }
            let children = pane.children();
            let next = (0..children.length())
                .filter_map(|n| children.item(n))
                .find(|e| {
                    e.get_attribute("data-order")
                        .and_then(|s| s.parse::<usize>().ok())
                        .is_some_and(|i| i > order)
                });
            pane.insert_before(&block, next.as_deref())?;
            block
        };
        section.set_inner_html(&html);
        sort::restore(&section)
    }

    fn done(&self) {
        let left = self.pending.get() - 1;
        self.pending.set(left);
        if left == 0 {
            // Only the initial placeholder can survive a complete round with
            // no usable output. Never erase previously loaded chains here.
            if self.poll.receiving() && !applying(&self.view) {
                for pane in &self.panels {
                    if let Ok(Some(spinner)) = pane.query_selector("p > em.spinning") {
                        spinner.set_class_name("");
                        spinner
                            .set_text_content(self.labels.0.get("unavailable").map(String::as_str));
                    }
                }
            }
            self.poll.finish();
        }
    }

    fn tick(self: &Rc<Self>) {
        if applying(&self.view) || !self.poll.request(false) {
            return;
        }
        let start = usize::from(self.missing_v4);
        self.pending.set((self.panels.len() - start) * TABLES.len());
        for panel in start..self.panels.len() {
            for (i, title) in TABLES.iter().enumerate() {
                let stack = if panel == 0 { "v4" } else { "v6" };
                let form = format!(
                    "token={}&source={stack}-{}",
                    self.token,
                    title.to_ascii_lowercase()
                );
                let page = self.clone();
                if post(self.path, &form, 10_000, move |code, reply| {
                    if code == 200 && page.poll.receiving() && !applying(&page.view) {
                        let _ = page.replace(panel, i, &reply);
                    }
                    page.done();
                })
                .is_err()
                {
                    self.done()
                }
            }
        }
    }

    fn toggle(
        &self,
        key: &str,
        flag: &Cell<bool>,
        button: &Element,
        on: &str,
        off: &str,
    ) -> Result<bool, JsValue> {
        let value = !flag.get();
        flag.set(value);
        button.set_attribute(key, if value { "true" } else { "false" })?;
        button.set_text_content(
            self.labels
                .0
                .get(if value { on } else { off })
                .map(String::as_str),
        );
        if let Some(elem) = button.dyn_ref::<HtmlElement>() {
            elem.blur()?;
        }
        Ok(value)
    }

    fn hide(&self, button: &Element) -> Result<(), JsValue> {
        let hide = self.toggle("data-hide-empty", &self.hide, button, "show", "hide")?;
        let nodes = self
            .view
            .query_selector_all(r#"[data-chain][data-empty="true"]"#)?;
        for i in 0..nodes.length() {
            if let Some(e) = nodes.item(i).and_then(|n| n.dyn_into::<HtmlElement>().ok()) {
                e.style()
                    .set_property("display", if hide { "none" } else { "" })?;
            }
        }
        Ok(())
    }

    fn counters(&self, button: &Element) -> Result<(), JsValue> {
        let raw = self.toggle("data-raw-counters", &self.raw, button, "human", "raw")?;
        let nodes = self.view.query_selector_all("[data-value]")?;
        for i in 0..nodes.length() {
            let Some(e) = nodes.item(i).and_then(|n| n.dyn_into::<Element>().ok()) else {
                continue;
            };
            let format = e.get_attribute("data-format");
            // Original UITable also emits data-value for a comment. In
            // raw mode it is shown as a number until the next poll. The
            // inverse walk stops at that unformatted value. Keep the
            // visible intermediate result without throwing null.format.
            if !raw && format.is_none() {
                break;
            }
            let value = e
                .get_attribute("data-value")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or_default();
            e.set_attribute("style", if raw { RAW } else { "" })?;
            e.set_text_content(Some(&counter(
                value,
                raw,
                format.as_deref() == Some("%.2mB"),
            )));
        }
        Ok(())
    }

    fn failure(&self, action: &str, code: u16) -> Result<(), JsValue> {
        let doc = self.view.owner_document().ok_or(JsValue::NULL)?;
        let root = doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?;
        let notice = doc.create_element("div")?;
        notice.set_class_name("alert-message fade-in");
        notice.set_attribute("style", "display:flex")?;
        // cgi-io reports HTTP status text. file.exec returns translated
        // ubus status text. Do not render either response body as markup.
        let reason = match (action, code) {
            ("restart", 403) => "Forbidden".to_owned(),
            ("restart", 404) => "Not Found".to_owned(),
            (_, 403) => self.labels.text("denied"),
            (_, 404) => self.labels.text("missing"),
            _ => self.labels.text("unknown"),
        };
        notice.set_inner_html(&format!(r#"<div style="flex:10"><p>{}</p></div><div style="flex:1 1 auto; display:flex"><button class="btn" style="margin-left:auto; margin-top:auto">{}</button></div>"#,self.labels.format(action,&[&reason]),self.labels.text("dismiss")));
        let dismiss = notice.query_selector("button")?.ok_or(JsValue::NULL)?;
        root.insert_before(&notice, root.first_child().as_ref())?;
        listen(&dismiss, "click", super::dismiss_notice)
    }

    fn act(self: &Rc<Self>, button: &Element, action: &str) -> Result<(), JsValue> {
        let names: &[&str] = match (action, self.panels.len()) {
            ("reset", 2) if self.missing_v4 => &["reset-v6"],
            ("reset", _) if self.missing_v4 => return Ok(()),
            ("reset", 2) => &["reset-v4", "reset-v6"],
            ("reset", _) => &["reset-v4"],
            ("restart", _) => &["restart"],
            _ => return Ok(()),
        };
        if button.has_attribute("disabled") {
            return Ok(());
        }
        button.set_attribute("disabled", "")?;
        button.class_list().add_1("spinning")?;
        let pending = Rc::new(Cell::new(names.len()));
        for &name in names {
            let reply = {
                let page = self.clone();
                let button = button.clone();
                let left = pending.clone();
                move |code: u16| {
                    if code != 200 {
                        let _ = page.failure(name, code);
                    }
                    left.set(left.get() - 1);
                    if left.get() == 0 {
                        let _ = button.remove_attribute("disabled");
                        let _ = button.class_list().remove_1("spinning");
                    }
                }
            };
            let callback = reply.clone();
            if post(
                self.path,
                &format!("token={}&source={name}", self.token),
                30_000,
                move |code, _| callback(code),
            )
            .is_err()
            {
                reply(0)
            }
        }
        Ok(())
    }

    fn clicked(self: &Rc<Self>, target: &Element) -> Result<(), JsValue> {
        if target.has_attribute("data-hide-empty") {
            self.hide(target)
        } else if target.has_attribute("data-raw-counters") {
            self.counters(target)
        } else if let Some(action) = target.get_attribute("data-action") {
            self.act(target, &action)
        } else if target.class_list().contains("jump") {
            jump(target)
        } else if let Some(th) = target.closest("th[data-sortable-row]")? {
            if self.panels.len() == 1 {
                sort::clicked(&th)?;
            }
            // Sorting rebuilds UITable rows from their stored cell values.
            // The dump-specific target links return on the next poll.
            let table = th.closest("table")?.ok_or(JsValue::NULL)?;
            let nodes = table.query_selector_all("td[data-value],.target.jump,tr.flash")?;
            for i in 0..nodes.length() {
                if let Some(e) = nodes.item(i).and_then(|n| n.dyn_into::<Element>().ok()) {
                    if let Some(comment) = e.get_attribute("data-value") {
                        e.set_text_content(Some(&comment));
                        e.remove_attribute("style")?;
                    } else {
                        e.class_list().remove_2("jump", "flash")?;
                    }
                }
            }
            Ok(())
        } else {
            Ok(())
        }
    }
}

pub(crate) fn attach(
    window: &Window,
    view: &Element,
    poll: Rc<Poll>,
) -> Result<impl FnMut() + use<>, JsValue> {
    let path = if window.location().pathname()?.contains("/nftables/") {
        "/cgi-bin/luci/admin/status/nftables/iptables"
    } else {
        "/cgi-bin/luci/admin/status/iptables"
    };
    let (token, labels) = settings(view, "data-legacy")?;
    let mut panels = vec![
        view.query_selector(r#"div[data-tab="iptables"]"#)?
            .ok_or(JsValue::NULL)?,
    ];
    if let Some(other) = view.query_selector(r#"div[data-tab="ip6tables"]"#)? {
        panels.push(other);
        tabs::attach(window, view.clone())?;
    }
    let page = Rc::new(Page {
        view: view.clone(),
        path,
        token,
        labels,
        missing_v4: view.query_selector("[data-missing-iptables]")?.is_some(),
        panels,
        poll,
        pending: Cell::new(0),
        hide: Cell::new(false),
        raw: Cell::new(false),
    });
    let target = page.clone();
    listen(view, "click", move |event| {
        if let Some(el) = event.target().and_then(|n| n.dyn_into::<Element>().ok()) {
            let _ = target.clicked(&el);
        }
    })?;
    Ok(move || page.tick())
}
