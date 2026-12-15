//! One delegated editor per page. Opening an Add doesn't allocate a section.
//! Reuse the same drag, keyboard, modal and Save & Apply paths for both grids.
use super::{Editor, attr, child, choices, grid, leds, mounts, target, widgets::items};
use crate::{
    changes::{self, Action},
    listen,
    value::Value,
};
use js_sys::{Array, JSON, Object, Reflect, encode_uri_component};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, KeyboardEvent};

pub(super) fn set(el: &Element, property: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(el, &property.into(), value).map(drop)
}

pub(super) fn encode(v: &JsValue) -> Result<String, JsValue> {
    Ok(encode_uri_component(&String::from(JSON::stringify(v)?)).into())
}

struct Page {
    form: Editor,
    values: Value,
    mounts: bool,
    moves: Array,
    overlay: Element,
    panel: Element,
}

impl Page {
    fn open(&self, button: &Element, sid: Option<String>) -> Result<(), JsValue> {
        let name = if self.mounts {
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
                if self.mounts {
                    self.values.get(id)
                } else {
                    self.values
                        .items()
                        .find(|v| v.get("id").raw() == id)
                        .ok_or(JsValue::NULL)?
                        .get("values")
                }
            }
            None => {
                self.panel.remove_attribute("data-edit")?;
                Value(Object::new().into())
            }
        };
        let id = sid.as_deref().unwrap_or("new");
        if self.mounts {
            mounts::fill(&self.panel, button, &name, id, &values)?;
        } else {
            leds::fill(&self.panel, id, &values)?;
        }
        changes::present(&self.overlay, ".cbi-modal")
    }

    fn dismiss(&self) -> Result<(), JsValue> {
        changes::close(&self.overlay)?;
        self.panel.set_attribute("hidden", "")?;
        self.panel.set_inner_html("");
        Ok(())
    }

    fn submit(&self, button: &Element, cmd: Array, apply: Option<Action>) -> Result<(), JsValue> {
        let before = String::from(encode_uri_component(&attr(&self.form.view, "data-before")?));
        let body = if self.mounts {
            let packed = mounts::pack(&self.form.view, &self.moves, &cmd)?;
            format!("before={before}&command={}", encode(&packed)?)
        } else {
            format!(
                "before={before}&moves={}&command={}",
                encode(&self.moves)?,
                encode(&cmd)?
            )
        };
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
                choices::click(&menu, el)?;
                if self.mounts {
                    mounts::dependencies(&self.panel)?;
                }
                return Ok(());
            }
            if el.class_list().contains("cbi-button-positive") {
                let input = if self.mounts {
                    mounts::read(&self.panel)?
                } else {
                    leds::read(&self.panel)?
                };
                let cmd = match self.panel.get_attribute("data-edit") {
                    Some(id) => Array::of3(&"edit".into(), &id.into(), &input),
                    None if self.mounts => Array::of3(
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
        if self.mounts && el.has_attribute("data-run") {
            return mounts::run(&self.form, el);
        }
        if let Some(row) = el.closest("tr[data-sid]")? {
            let id = attr(&row, "data-sid")?;
            if el.class_list().contains("cbi-button-edit") {
                return self.open(el, Some(id));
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
        } else if el.class_list().contains("cbi-button-add") {
            return self.open(el, None);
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
                choices::create(&menu, el)?;
                if self.mounts {
                    mounts::dependencies(&self.panel)?;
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
    let mounts = view.has_attribute("data-mounts");
    let page = Rc::new(Page {
        form: Editor::new(view)?,
        mounts,
        values: Value(JSON::parse(&attr(
            view,
            if mounts { "data-values" } else { "data-before" },
        )?)?),
        moves: Array::new(),
        overlay,
        panel,
    });
    let writable = !child(view, ".cbi-button-save")?.has_attribute("disabled");
    for table in items(view, "table.cbi-section-table")? {
        grid::attach(table, &page.moves, writable)?;
    }
    set(
        &child(view, ".cbi-page-actions .cbi-dropdown")?,
        "value",
        &"0".into(),
    )?;
    let ui = page.clone();
    listen(doc, "click", move |ev| {
        if let Some(el) = target(&ev) {
            if ui.panel.contains(Some(&el))
                && let Ok(Some(tab)) = el.closest(".cbi-tabmenu [data-tab]")
            {
                ev.prevent_default();
                if let Some(name) = tab.get_attribute("data-tab") {
                    let _ = mounts::select(&ui.panel, &name);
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
    if mounts {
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
