//! One delegated dialog. Opening and dismissing an Add never allocate
//! a UCI section; the server assigns the identity on successful Save.
mod choices;

use super::{
    Editor, attr, child, grid, target, value,
    widgets::{checked, items},
};
use crate::{
    changes::{self, Action},
    listen,
    value::Value,
};
use js_sys::{Array, JSON, Object, Reflect, encode_uri_component};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, KeyboardEvent};

fn set(el: &Element, property: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(el, &property.into(), value).map(drop)
}

fn dependencies(panel: &Element, update_hint: bool) -> Result<(), JsValue> {
    let trigger = child(panel, "[data-key=trigger]")?;
    let select = child(&trigger, "select")?;
    let selected = value(&select)?;
    if update_hint
        && let Some(node) = trigger.query_selector(".cbi-value-description")?
        && let Some(hint) = select
            .query_selector("option:checked")?
            .and_then(|o| o.get_attribute("data-hint"))
    {
        node.set_text_content(Some(&hint));
    }
    for field in items(panel, "[data-when]")? {
        let when = attr(&field, "data-when")?;
        field
            .class_list()
            .toggle_with_force("hidden", !when.is_empty() && when != selected)?;
    }
    Ok(())
}

fn fill(panel: &Element, id: &str, values: &Value) -> Result<(), JsValue> {
    for field in items(panel, ".cbi-value")? {
        let name = attr(&field, "data-name")?;
        let input = values.get(&attr(&field, "data-key")?);
        let widget = format!("widget.cbid.system.{id}.{name}");
        field.set_id(&format!("cbi-system-{id}-{name}"));
        child(&field, ".cbi-value-title")?.set_attribute("for", &widget)?;
        if let Some(menu) = field.query_selector(".cbi-dropdown")? {
            menu.set_id(&format!("cbid.system.{id}.{name}"));
            choices::fill(&menu, &input)?;
        } else if let Some(select) = field.query_selector("select")? {
            select.set_id(&widget);
            if input.present() {
                let current = input.raw();
                set(&select, "value", &current.clone().into())?;
                if value(&select)? != current {
                    let option = panel
                        .owner_document()
                        .ok_or(JsValue::NULL)?
                        .create_element("option")?;
                    option.set_attribute("value", &current)?;
                    option.set_text_content(Some(&current));
                    select.append_child(&option)?;
                    set(&select, "value", &current.into())?;
                }
            }
        } else {
            let control = child(&field, "input")?;
            control.set_id(&widget);
            if control.get_attribute("type").as_deref() == Some("checkbox") {
                child(&field, ".cbi-checkbox label")?.set_attribute("for", &widget)?;
                set(&control, "checked", &(input.raw() == "1").into())?;
            } else {
                set(
                    &control,
                    "value",
                    &input.0.as_string().unwrap_or_default().into(),
                )?;
            }
        }
    }
    dependencies(panel, values.get("trigger").present())
}

fn read(panel: &Element) -> Result<JsValue, JsValue> {
    let values = Object::new();
    for field in items(panel, ".cbi-value:not(.hidden)")? {
        let key = attr(&field, "data-key")?;
        let item = if let Some(menu) = field.query_selector(".cbi-dropdown")? {
            choices::read(&menu)?
        } else if let Some(flag) = field.query_selector("input[type=checkbox]")? {
            JsValue::from_str(if checked(&flag)? { "1" } else { "0" })
        } else {
            value(&child(&field, "input,select")?)?.into()
        };
        Reflect::set(&values, &key.into(), &item)?;
    }
    Ok(values.into())
}

struct Page {
    form: Editor,
    before: Value,
    moves: Array,
    overlay: Element,
    panel: Element,
}

impl Page {
    fn open(&self, sid: Option<String>) -> Result<(), JsValue> {
        let html = child(&self.form.view, "#led-edit")?.inner_html();
        self.panel.set_inner_html(&html);
        let values = if let Some(id) = sid.as_deref() {
            self.panel.set_attribute("data-edit", id)?;
            self.before
                .items()
                .find(|v| v.get("id").raw() == id)
                .ok_or(JsValue::NULL)?
                .get("values")
        } else {
            self.panel.remove_attribute("data-edit")?;
            Value(Object::new().into())
        };
        fill(&self.panel, sid.as_deref().unwrap_or("new"), &values)?;
        changes::present(&self.overlay, ".cbi-modal")
    }

    fn dismiss(&self) -> Result<(), JsValue> {
        changes::close(&self.overlay)?;
        self.panel.set_attribute("hidden", "")?;
        self.panel.set_inner_html("");
        Ok(())
    }

    fn submit(&self, button: &Element, cmd: Array, apply: Option<Action>) -> Result<(), JsValue> {
        let encode = |v: &JsValue| -> Result<String, JsValue> {
            Ok(encode_uri_component(&String::from(JSON::stringify(v)?)).into())
        };
        let body = format!(
            "before={}&moves={}&command={}",
            encode(&self.before.0)?,
            encode(&self.moves)?,
            encode(&cmd)?
        );
        self.form
            .request(button, &body, move |reply| changes::saved(&reply, apply))
    }

    fn click(&self, el: &Element) -> Result<(), JsValue> {
        if self.form.view.has_attribute("data-pending") {
            return Ok(());
        }
        for scope in [&self.form.view, &self.panel] {
            if let Some(menu) = scope.query_selector(".cbi-dropdown[open]")?
                && !menu.contains(Some(el))
            {
                changes::fold(&menu)?;
            }
        }
        if el.closest("[disabled]")?.is_some() {
            return Ok(());
        }
        if self.panel.contains(Some(el)) {
            if let Some(menu) = el.closest(".cbi-dropdown")? {
                return choices::click(&menu, el);
            }
            if el.class_list().contains("cbi-button-positive") {
                let input = read(&self.panel)?;
                let cmd = match self.panel.get_attribute("data-edit") {
                    Some(id) => Array::of3(&"edit".into(), &id.into(), &input),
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
        if let Some(row) = el.closest("tr[data-sid]")? {
            let id = attr(&row, "data-sid")?;
            if el.class_list().contains("cbi-button-edit") {
                return self.open(Some(id));
            }
            if el.class_list().contains("cbi-button-remove") {
                return self.submit(el, Array::of2(&"remove".into(), &id.into()), None);
            }
        } else if let Some(header) = el.closest("th[data-sortable-row]")? {
            grid::sort_by(&header, &self.moves)?;
        } else if el.class_list().contains("cbi-button-add") {
            return self.open(None);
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

    fn keyboard(&self, el: &Element, ev: &KeyboardEvent) -> Result<(), JsValue> {
        if self.form.view.has_attribute("data-pending") || el.closest("[disabled]")?.is_some() {
            return Ok(());
        }
        let key = ev.key();
        if let Some(menu) = el.closest(".cbi-dropdown")? {
            if key == "Enter" && el.class_list().contains("create-item-input") {
                ev.prevent_default();
                return choices::create(&menu, el);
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
        if key == "Escape" && self.panel.query_selector(".cbi-dropdown[open]")?.is_none() {
            ev.prevent_default();
            self.dismiss()?;
        }
        Ok(())
    }
}

pub(super) fn attach(doc: &Document, view: &Element) -> Result<(), JsValue> {
    let overlay = changes::overlay(doc)?;
    let panel = doc.create_element("div")?;
    panel.set_class_name("modal cbi-modal");
    panel.set_attribute("role", "dialog")?;
    panel.set_attribute("aria-modal", "true")?;
    panel.set_attribute("hidden", "")?;
    overlay.append_child(&panel)?;
    let page = Rc::new(Page {
        form: Editor::new(view)?,
        before: Value(JSON::parse(&attr(view, "data-before")?)?),
        moves: Array::new(),
        overlay,
        panel,
    });
    let writable = !child(view, ".cbi-button-save")?.has_attribute("disabled");
    grid::attach(child(view, "table")?, &page.moves, writable)?;
    set(
        &child(view, ".cbi-page-actions .cbi-dropdown")?,
        "value",
        &"0".into(),
    )?;
    let ui = page.clone();
    listen(doc, "click", move |ev| {
        if let Some(el) = target(&ev) {
            let _ = ui.click(&el);
        }
    })?;
    let dialog = page.panel.clone();
    listen(&page.panel, "change", move |event| {
        if let Some(input) = target(&event)
            && input
                .matches("[data-key=trigger] select")
                .unwrap_or_default()
        {
            let _ = dependencies(&dialog, true);
        }
    })?;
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
