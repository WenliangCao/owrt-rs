//! One delegated editor per page. Opening an Add doesn't allocate a section.
//! Reuse the same drag, keyboard, modal and Save & Apply paths for the UCI grids.
use super::{
    Editor, attr, child, choices, fw, grid, instances, ipset, leds, mounts, routing, target,
    widgets::{checked, items},
};
use crate::{
    changes::{self, Action},
    listen,
    value::Value,
};
use js_sys::{Array, JSON, Object, Reflect, encode_uri_component};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlElement, KeyboardEvent};

pub(super) fn set(el: &Element, property: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(el, &property.into(), value).map(drop)
}

pub(super) fn encode(v: &JsValue) -> Result<String, JsValue> {
    Ok(encode_uri_component(&String::from(JSON::stringify(v)?)).into())
}

fn tab_state(panel: &Element) -> Option<(web_sys::Storage, String)> {
    let storage = web_sys::window()?.session_storage().ok()??;
    let id = panel.get_attribute("data-edit")?;
    let kind = panel.get_attribute("data-kind")?;
    Some((storage, format!("luci-rs.tabs.{kind}.{id}")))
}

fn select(panel: &Element, tab: &str) -> Result<(), JsValue> {
    crate::tabs::select(panel, tab, false)?;
    if let Some((storage, key)) = tab_state(panel) {
        let _ = storage.set_item(&key, tab);
    }
    Ok(())
}

pub(super) fn inline(view: &Element) -> Result<JsValue, JsValue> {
    let enabled = Array::new();
    for row in items(view, "tr[data-sid]")? {
        let on = checked(&child(&row, "input[type=checkbox]")?)?;
        enabled.push(&Array::of2(&attr(&row, "data-sid")?.into(), &on.into()));
    }

    Ok(Object::from_entries(&enabled)?.into())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grid {
    Led,
    Mount,
    Routing,
    Ipset,
    Policy,
    Instances,
}

struct Page {
    form: Editor,
    values: RefCell<Value>,
    grid: Grid,
    moves: Array,
    panel: Element,
}

impl Page {
    fn open(&self, button: &Element, sid: Option<String>) -> Result<(), JsValue> {
        let name = if self.grid != Grid::Led {
            attr(
                &button.closest("[data-grid]")?.ok_or(JsValue::NULL)?,
                "data-grid",
            )?
        } else {
            "led".to_owned()
        };
        let template = child(&self.form.view, &format!("#{name}-edit"))?;
        self.panel.set_inner_html(&template.inner_html());
        self.panel.set_attribute("data-kind", &name)?;
        let values = match sid.as_deref() {
            Some(id) => {
                self.panel.set_attribute("data-edit", id)?;
                if self.grid != Grid::Led {
                    self.values.borrow().get(id)
                } else {
                    self.values
                        .borrow()
                        .items()
                        .find(|v| v.get("id").raw() == id)
                        .ok_or(JsValue::NULL)?
                        .get("values")
                }
            }
            None => {
                self.panel.remove_attribute("data-edit")?;
                if name == "zone" {
                    Value(JSON::parse(&attr(&self.form.view, "data-zone-defaults")?)?)
                } else {
                    Value(Object::new().into())
                }
            }
        };
        let id = sid.as_deref().unwrap_or("new");
        match self.grid {
            Grid::Instances => instances::fill(&self.panel, id, &values)?,
            Grid::Mount => mounts::fill(&self.panel, button, &name, id, &values)?,
            Grid::Led => leds::fill(&self.panel, id, &values)?,
            Grid::Ipset => ipset::fill(&self.form, &self.panel, id, &values)?,
            Grid::Policy => fw::fill(&self.form, &self.panel, id, &values)?,
            Grid::Routing => routing::fill(&self.form, &self.panel, id, &values)?,
        }
        if name != "led"
            && name != "swap"
            && let Some((storage, key)) = tab_state(&self.panel)
            && let Some(tab) = storage.get_item(&key).ok().flatten()
            && (tab == "advanced"
                || (tab == "timed" && self.grid == Grid::Policy && name != "zone")
                || (tab == "conntrack" && name == "zone"))
        {
            crate::tabs::select(&self.panel, &tab, false)?;
        }
        // Installing the UCI review replaces its overlay. Reattach the
        // existing editor (including its listeners) to the current one.
        let doc = self.form.view.owner_document().ok_or(JsValue::NULL)?;
        let overlay = changes::overlay(&doc)?;
        overlay.append_child(&self.panel)?;
        changes::present(&overlay, ".cbi-modal")?;
        if self.grid == Grid::Instances {
            button.set_attribute("data-instance-opener", "")?;
            let heading = child(&self.panel, "h4")?;
            heading.set_id("instance-title");
            heading.set_attribute("tabindex", "-1")?;
            self.panel
                .set_attribute("aria-labelledby", "instance-title")?;
            child(&self.panel, ".button-row button:not(.cbi-button-positive)")?
                .set_attribute("data-dismiss-on-escape", "")?;
            heading.unchecked_ref::<HtmlElement>().focus()?;
        }
        Ok(())
    }

    fn dismiss(&self) -> Result<(), JsValue> {
        let overlay = self.panel.parent_element().ok_or(JsValue::NULL)?;
        changes::close(&overlay)?;
        self.panel.set_attribute("hidden", "")?;
        self.panel.set_inner_html("");
        if self.grid == Grid::Instances
            && let Some(button) = self.form.view.query_selector("[data-instance-opener]")?
        {
            button.remove_attribute("data-instance-opener")?;
            button.unchecked_ref::<HtmlElement>().focus()?;
        }
        Ok(())
    }

    // LuCI keeps the add dialog defaults from the moment the map was
    // opened, even as the user stages new policies on this page. Reuse
    // the table and tbody: handlers stay attached exactly once, while
    // every editable value and option comes from a fresh server read.
    fn refresh_zones(&self, reply: &str) -> Result<(), JsValue> {
        use web_sys::{DomParser, SupportedType};
        let doc = DomParser::new()?.parse_from_string(reply, SupportedType::TextHtml)?;
        let old = &self.form.view;
        let fresh = doc
            .query_selector("#view[data-zones]")?
            .ok_or(JsValue::NULL)?;
        if attr(&fresh, "data-token")? != attr(old, "data-token")?
            || child(&fresh, ".cbi-button-save")?.has_attribute("disabled")
        {
            return Err(JsValue::NULL);
        }
        let values = attr(&fresh, "data-values")?;
        let rows = Value(JSON::parse(&values)?);
        let table = child(old, "table")?;
        let replacement = child(&fresh, "table")?;
        if !self.panel.has_attribute("hidden") {
            self.dismiss()?;
        }
        changes::install_parsed_review(&doc)?.append_child(&self.panel)?;
        for selector in ["thead", "tbody"] {
            let src = child(&replacement, selector)?;
            let dest = child(&table, selector)?;
            dest.set_text_content(None);
            while let Some(node) = src.first_child() {
                dest.append_child(&node)?;
            }
        }
        replacement.replace_with_with_node_1(&table)?;
        for selector in ["#cbi-firewall", "#zone-edit"] {
            let updated = child(&fresh, selector)?;
            child(old, selector)?.replace_with_with_node_1(&updated)?;
        }
        old.set_attribute("data-values", &values)?;
        old.set_attribute("data-before", &attr(&fresh, "data-before")?)?;
        self.values.replace(rows);
        self.moves.set_length(0);
        inline_menus(old)?;
        grid::prepare(&table, true)
    }
    fn submit(
        self: &Rc<Self>,
        button: &Element,
        cmd: Array,
        apply: Option<Action>,
    ) -> Result<(), JsValue> {
        let before = String::from(encode_uri_component(&attr(&self.form.view, "data-before")?));
        let body = match self.grid {
            Grid::Led => format!(
                "before={before}&moves={}&command={}",
                encode(&self.moves)?,
                encode(&cmd)?
            ),
            Grid::Mount | Grid::Routing | Grid::Ipset | Grid::Policy | Grid::Instances => {
                let packed = if self.grid == Grid::Mount {
                    mounts::pack(&self.form.view, &self.moves, &cmd)?
                } else {
                    // Editing a modal must not also commit unsaved table checkboxes.
                    let flags = match cmd.get(0).as_string().as_deref() {
                        Some("edit" | "add") => JsValue::NULL,
                        _ if self.grid == Grid::Instances => {
                            let remove = if cmd.get(0).as_string().as_deref() == Some("remove") {
                                cmd.get(1).as_string()
                            } else {
                                None
                            };
                            if let Some(problem) = self.form.validate(remove.as_deref())? {
                                return self.form.error(&problem);
                            }
                            instances::inline(&self.form.view, remove.as_deref())?
                        }
                        _ if self.form.view.has_attribute("data-zones") => {
                            fw::inline(&self.form.view)?
                        }
                        _ => inline(&self.form.view)?,
                    };
                    Array::of3(&self.moves, &flags, &cmd)
                };
                format!("before={before}&command={}", encode(&packed)?)
            }
        };
        let page = self.clone();
        self.form.request(button, &body, move |reply| {
            if apply.is_none()
                && !reply.is_empty()
                && page.form.view.has_attribute("data-zones")
                && page.refresh_zones(&reply).is_ok()
            {
                return Ok(());
            }
            // An absent or unusable readback permits a fresh GET only.
            changes::saved(&reply, apply)
        })
    }

    fn close_other(&self, el: &Element) -> Result<(), JsValue> {
        for scope in [&self.form.view, &self.panel] {
            if let Some(menu) = scope.query_selector(".cbi-dropdown[open]")?
                && !menu.contains(Some(el))
            {
                changes::collapse(&menu)?;
            }
        }
        Ok(())
    }

    fn click(self: &Rc<Self>, el: &Element) -> Result<(), JsValue> {
        if self.form.view.has_attribute("data-pending") {
            return Ok(());
        }
        if el.closest(".cbi-dropdown")?.is_some() {
            self.close_other(el)?;
        }
        if el.closest("[disabled]")?.is_some() {
            return Ok(());
        }
        if self.panel.contains(Some(el)) {
            if self.grid == Grid::Ipset
                && let Some(field) = el.closest("[data-name=loadfile]")?
            {
                return super::files::click(&self.form, &field, el);
            }
            if matches!(self.grid, Grid::Ipset | Grid::Policy | Grid::Instances)
                && super::widgets::click_list(&self.form, el)?
            {
                return Ok(());
            }
            if let Some(menu) = el.closest(".cbi-dropdown")? {
                choices::click(&menu, el)?;
                if self.grid == Grid::Mount {
                    mounts::dependencies(&self.panel)?;
                } else if self.grid == Grid::Policy {
                    fw::validate(&self.form, &self.panel, Some(&menu))?;
                }
                return Ok(());
            }
            if el.class_list().contains("cbi-button-positive") {
                let input = match self.grid {
                    Grid::Led => leds::read(&self.panel)?,
                    Grid::Mount => mounts::read(&self.panel)?,
                    Grid::Instances => match instances::read(&self.form, &self.panel)? {
                        Some(v) => v,
                        None => return Ok(()),
                    },
                    Grid::Ipset => match ipset::read(&self.form, &self.panel)? {
                        Some(v) => v,
                        None => return Ok(()),
                    },
                    Grid::Policy => match fw::read(&self.form, &self.panel)? {
                        Some(v) => v,
                        None => return Ok(()),
                    },
                    Grid::Routing => match routing::read(&self.form, &self.panel)? {
                        Some(v) => v,
                        None => return Ok(()),
                    },
                };
                let cmd = match self.panel.get_attribute("data-edit") {
                    Some(id) => Array::of3(&"edit".into(), &id.into(), &input),
                    None if self.grid != Grid::Led => Array::of3(
                        &"add".into(),
                        &attr(&self.panel, "data-kind")?.into(),
                        &input,
                    ),
                    None => Array::of2(&"add".into(), &input),
                };
                return self.submit(el, cmd, None);
            }
            if el.class_list().contains("cbi-button") {
                return self.dismiss();
            }
            return Ok(());
        }
        if !self.form.view.contains(Some(el)) {
            return Ok(());
        }
        if self.grid == Grid::Instances {
            if super::widgets::click_list(&self.form, el)? {
                return Ok(());
            }
            if let Some(menu) = el.closest("[data-choice]")? {
                return choices::click(&menu, el);
            }
            if el.has_attribute("data-new-instance") || el.has_attribute("data-new-tag") {
                let create = el.closest(".cbi-section-create")?.ok_or(JsValue::NULL)?;
                let name = super::value(&child(&create, ".cbi-section-create-name")?)?;
                let op = if el.has_attribute("data-new-tag") {
                    "tag"
                } else {
                    "instance"
                };
                return self.submit(el, Array::of2(&op.into(), &name.into()), None);
            }
            if let Some(id) = el.get_attribute("data-remove-instance") {
                return self.submit(el, Array::of2(&"remove".into(), &id.into()), None);
            }
            if el.class_list().contains("cbi-button-add")
                && let Some(table) = el.closest("[data-inline]")?
            {
                return self.submit(
                    el,
                    Array::of2(&"append".into(), &attr(&table, "data-grid")?.into()),
                    None,
                );
            }
        }
        if self.grid == Grid::Mount && el.has_attribute("data-run") {
            return mounts::run(&self.form, el);
        }
        if let Some(row) = el.closest("tr[data-sid]")? {
            let id = attr(&row, "data-sid")?;
            if el.class_list().contains("cbi-button-edit") {
                return self.open(el, Some(id));
            }
            if matches!(self.grid, Grid::Routing | Grid::Ipset | Grid::Policy)
                && el.class_list().contains("cbi-button-neutral")
            {
                return self.submit(el, Array::of2(&"clone".into(), &id.into()), None);
            }
            if el.class_list().contains("cbi-button-remove") {
                return self.submit(el, Array::of2(&"remove".into(), &id.into()), None);
            }
        } else if let Some(header) = el.closest("th[data-sortable-row]")? {
            if header.has_attribute("data-name") {
                grid::sort_by(&header, &self.moves)?;
            } else {
                crate::sort::clicked(&header)?;
            }
            if self.grid == Grid::Instances {
                crate::sort::announce_sort(&header.parent_element().ok_or(JsValue::NULL)?)?;
            }
        } else if el.class_list().contains("cbi-button-add") {
            return self.open(el, None);
        } else if let Some(menu) = el.closest("[data-zone-id] .cbi-dropdown")? {
            choices::click(&menu, el)?;
        } else if let Some(menu) = el.closest(".cbi-page-actions .cbi-dropdown")? {
            if let Some(action) = changes::combo(&menu, el)? {
                return self.submit(&menu, Array::of1(&"save".into()), Some(action));
            }
        } else if el.class_list().contains("cbi-button-save") {
            return self.submit(el, Array::of1(&"save".into()), None);
        } else if el.class_list().contains("cbi-button-reset") {
            web_sys::window()
                .ok_or(JsValue::NULL)?
                .location()
                .reload()?;
        }
        Ok(())
    }

    fn keyboard(self: &Rc<Self>, el: &Element, ev: &KeyboardEvent) -> Result<(), JsValue> {
        if self.form.view.has_attribute("data-pending") || el.closest("[disabled]")?.is_some() {
            return Ok(());
        }
        let key = ev.key();
        if matches!(self.grid, Grid::Ipset | Grid::Policy | Grid::Instances)
            && el.closest(".cbi-dynlist")?.is_some()
        {
            if el.closest(".cbi-dropdown")?.is_none() {
                return super::widgets::keyboard(&self.form, ev, el);
            }
            if key == "Enter" && el.class_list().contains("create-item-input") {
                ev.prevent_default();
                return super::widgets::custom_choice(el);
            }
        }
        if let Some(menu) = el.closest(".cbi-dropdown")? {
            if self.grid == Grid::Instances
                && menu.closest(".cbi-page-actions")?.is_none()
                && (matches!(key.as_str(), "ArrowUp" | "ArrowDown")
                    || (key == "Escape" && menu.has_attribute("open")))
            {
                return super::widgets::keyboard(&self.form, ev, el);
            }
            if key == "Enter" && el.class_list().contains("create-item-input") {
                ev.prevent_default();
                // An invalid custom entry consumes Enter before the menu
                // can commit it. The draft stays editable for another try.
                if el.class_list().contains("cbi-input-invalid") {
                    el.class_list().remove_1("cbi-input-invalid")?;
                    return Ok(());
                }
                choices::create(&menu, el)?;
                if self.grid == Grid::Mount {
                    mounts::dependencies(&self.panel)?;
                } else if self.grid == Grid::Policy {
                    fw::validate(&self.form, &self.panel, Some(&menu))?;
                    if menu.class_list().contains("cbi-input-invalid")
                        && menu
                            .closest("[data-name=dscp],[data-name=set_dscp]")?
                            .is_some()
                    {
                        el.class_list().add_1("cbi-input-invalid")?;
                    }
                }
                return Ok(());
            }
            if key == "ArrowDown" && !menu.has_attribute("open") {
                ev.prevent_default();
                return changes::open_dropdown(&menu);
            }
            if matches!(key.as_str(), "Enter" | " ")
                && !el.class_list().contains("create-item-input")
            {
                ev.prevent_default();
                return self.click(el);
            }
        }
        if key == "Escape"
            && self.panel.contains(Some(el))
            && self.panel.query_selector(".cbi-dropdown[open]")?.is_none()
        {
            ev.prevent_default();
            self.dismiss()?;
        }
        Ok(())
    }
}

fn inline_menus(view: &Element) -> Result<(), JsValue> {
    for menu in items(view, "[data-zone-id] .cbi-dropdown")? {
        let selected = child(&menu, "li[selected]")?;
        set(&menu, "value", &attr(&selected, "data-value")?.into())?;
    }
    Ok(())
}

pub(super) fn attach(doc: &Document, view: &Element) -> Result<(), JsValue> {
    let overlay = changes::overlay(doc)?;
    let panel = doc.create_element("div")?;
    panel.set_class_name("modal cbi-modal");
    panel.set_attribute("role", "dialog")?;
    panel.set_attribute("aria-modal", "true")?;
    panel.set_attribute("hidden", "")?;
    overlay.append_child(&panel)?;
    let grid = if view.has_attribute("data-dns") || view.has_attribute("data-dhcp") {
        Grid::Instances
    } else if view.has_attribute("data-mounts") {
        Grid::Mount
    } else if view.has_attribute("data-policy") {
        Grid::Policy
    } else if view.has_attribute("data-ipsets") {
        Grid::Ipset
    } else if view.has_attribute("data-routes") {
        Grid::Routing
    } else {
        Grid::Led
    };
    let page = Rc::new(Page {
        form: Editor::new(view)?,
        grid,
        values: RefCell::new(Value(JSON::parse(&attr(
            view,
            if grid == Grid::Led {
                "data-before"
            } else {
                "data-values"
            },
        )?)?)),
        moves: Array::new(),
        panel,
    });
    inline_menus(view)?;
    let writable = !child(view, ".cbi-button-save")?.has_attribute("disabled");
    for table in items(view, "table.cbi-section-table")? {
        grid::attach(table, &page.moves, writable)?;
    }
    if grid == Grid::Instances {
        instances::attach(&page.form, &page.panel)?
    }
    set(
        &child(view, ".cbi-page-actions .cbi-dropdown")?,
        "value",
        &"0".into(),
    )?;
    // A click generated by a hardware keyboard on a touch device is
    // not an outside tap. In either case keep focus at the new target.
    let win = web_sys::window().ok_or(JsValue::NULL)?;
    let touch = Reflect::has(&win, &"ontouchstart".into())?;
    let ui = page.clone();
    listen(doc, if touch { "touchstart" } else { "click" }, move |ev| {
        if let Some(el) = target(&ev) {
            let _ = ui.close_other(&el);
        }
    })?;
    let ui = page.clone();
    listen(doc, "click", move |ev| {
        if let Some(el) = target(&ev) {
            if matches!(el.closest(".cbi-filebrowser a"), Ok(Some(_))) {
                ev.prevent_default();
            }
            if ui.panel.contains(Some(&el))
                && let Ok(Some(tab)) = el.closest(".cbi-tabmenu [data-tab]")
            {
                ev.prevent_default();
                if let Some(name) = tab.get_attribute("data-tab") {
                    let _ = select(&ui.panel, &name);
                }
            } else if ui.click(&el).is_err() {
                let _ = ui.form.error(&ui.form.tr("Request failed"));
            }
        }
    })?;
    let dialog = page.panel.clone();
    listen(&page.panel, "change", move |event| {
        if let Some(input) = target(&event)
            && input
                .matches("[data-key=trigger] select")
                .unwrap_or_default()
        {
            let _ = leds::dependencies(&dialog, true);
        }
    })?;
    if grid == Grid::Policy {
        // Dynamic list Enter consults the preceding validation result.
        // Like LuCI, validate these fields on keyup, not on paste/input.
        let typing = if view.has_attribute("data-zones") {
            "keyup"
        } else {
            "input"
        };
        for event in [typing, "change", "focusout"] {
            let ui = page.clone();
            listen(&page.panel, event, move |ev| {
                if let Some(input) = target(&ev)
                    && input
                        .matches(".cbi-input-text,select,input[type=checkbox]")
                        .unwrap_or(false)
                {
                    let _ = fw::validate(&ui.form, &ui.panel, Some(&input));
                }
            })?;
        }
    }
    if matches!(grid, Grid::Ipset | Grid::Policy | Grid::Instances) {
        super::widgets::lists(&page.panel)?;
    }
    if grid == Grid::Ipset {
        super::files::bind(&page.panel)?;
    }
    if matches!(grid, Grid::Routing | Grid::Ipset) {
        for event in ["input", "change", "focusout"] {
            let ui = page.clone();
            listen(&page.panel, event, move |ev| {
                if let Some(input) = target(&ev)
                    && input.class_list().contains("cbi-input-text")
                {
                    let _ = ui.form.mark(&input);
                }
            })?;
        }
    }
    if grid != Grid::Led && !touch {
        for (event, on) in [("focusin", true), ("focusout", false)] {
            listen(&page.panel, event, move |ev| {
                if let Some(node) = target(&ev)
                    && node.class_list().contains("cbi-dropdown")
                {
                    let _ = node.class_list().toggle_with_force("focus", on);
                }
            })?;
        }
    }
    for root in [&page.panel, view] {
        let ui = page.clone();
        listen(root, "keydown", move |ev| {
            if let Some(el) = target(&ev)
                && let Some(event) = ev.dyn_ref::<KeyboardEvent>()
            {
                let _ = ui.keyboard(&el, event);
            }
        })?;
    }
    Ok(())
}
