//! Bootstrap tab selection belongs to this browser and page, not to UCI.
use crate::{listen, sort};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{CustomEvent, CustomEventInit, Document, Element, Storage, Window};

fn select(view: &Element, name: &str, initial: bool) -> Result<(), JsValue> {
    let tabs = view.query_selector_all(".cbi-tabmenu li[data-tab]")?;
    let panels = view.query_selector_all(".cbi-section[data-tab]")?;
    for index in 0..tabs.length() {
        let tab = tabs
            .item(index)
            .ok_or(JsValue::NULL)?
            .dyn_into::<Element>()?;
        let pane = panels
            .item(index)
            .ok_or(JsValue::NULL)?
            .dyn_into::<Element>()?;
        let active = tab.get_attribute("data-tab").as_deref() == Some(name);
        tab.set_class_name(if active {
            "cbi-tab"
        } else {
            "cbi-tab-disabled"
        });
        if active {
            pane.set_attribute("data-tab-active", "true")?;
            let detail = js_sys::Object::new();
            js_sys::Reflect::set(&detail, &"tab".into(), &name.into())?;
            let init = CustomEventInit::new();
            init.set_detail(&detail);
            let event = CustomEvent::new_with_event_init_dict("cbi-tab-active", &init)?;
            pane.dispatch_event(&event)?;
        } else if initial {
            pane.remove_attribute("data-tab-active")?;
        } else {
            pane.set_attribute("data-tab-active", "false")?;
        }
    }
    Ok(())
}

fn remember(storage: Option<&Storage>, key: &str, name: &str) {
    if let Some(storage) = storage {
        let _ = storage.set_item(key, name);
    }
}

pub(super) fn activate(window: &Window, doc: &Document) -> Result<(), JsValue> {
    let Some(view) = doc.query_selector("[data-routing]")? else {
        return Ok(());
    };
    let storage = window.session_storage().ok().flatten();
    let key = format!("luci-rs.tabs.{}", window.location().pathname()?);
    let name = storage
        .as_ref()
        .and_then(|store| store.get_item(&key).ok().flatten());
    let active = if name.as_deref() == Some("ipv6routing") {
        "ipv6routing"
    } else {
        "ipv4routing"
    };
    select(&view, active, true)?;
    remember(storage.as_ref(), &key, active);
    sort::restore(&view)?;
    let container = view.clone();
    listen(&view, "click", move |event| {
        let Some(target) = event
            .target()
            .and_then(|node| node.dyn_into::<Element>().ok())
        else {
            return;
        };
        if let Ok(Some(th)) = target.closest("th[data-sortable-row]") {
            let _ = sort::clicked(&th);
        } else if let Ok(Some(tab)) = target.closest(".cbi-tabmenu li[data-tab]") {
            event.prevent_default();
            if tab.class_list().contains("cbi-tab-disabled")
                && let Some(name) = tab.get_attribute("data-tab")
                && select(&container, &name, false).is_ok()
            {
                remember(storage.as_ref(), &key, &name);
            }
        }
    })
}
