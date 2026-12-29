//! Bootstrap tab selection belongs to this browser and page, not to UCI.
use crate::{listen, sort};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{CustomEvent, CustomEventInit, Element, Storage, Window};

pub(super) fn select(view: &Element, name: &str, initial: bool) -> Result<(), JsValue> {
    let tabs = view.query_selector_all(".cbi-tabmenu li[data-tab]")?;
    let panels =
        view.query_selector_all(".cbi-section[data-tab], div[data-initialized] > div[data-tab]")?;
    select_pairs(tabs, panels, name, initial)
}

pub(super) fn select_pairs(
    tabs: web_sys::NodeList,
    panels: web_sys::NodeList,
    name: &str,
    initial: bool,
) -> Result<(), JsValue> {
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
        if let Some(link) = tab.query_selector(":scope > a[aria-current]")? {
            link.set_attribute("aria-current", if active { "true" } else { "false" })?;
        }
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

pub(super) fn attach(window: &Window, view: Element) -> Result<(), JsValue> {
    let Some(first) = view.query_selector(".cbi-tabmenu li[data-tab]")? else {
        return Ok(());
    };
    let storage = window.session_storage().ok().flatten();
    let key = format!("luci-rs.tabs.{}", window.location().pathname()?);
    let mut active = first.get_attribute("data-tab").ok_or(JsValue::NULL)?;
    if let Some(saved) = storage
        .as_ref()
        .and_then(|s| s.get_item(&key).ok().flatten())
    {
        let tabs = view.query_selector_all(".cbi-tabmenu li[data-tab]")?;
        for i in 0..tabs.length() {
            if let Some(tab) = tabs.item(i).and_then(|t| t.dyn_into::<Element>().ok())
                && tab.get_attribute("data-tab").as_deref() == Some(&saved)
            {
                active = saved;
                break;
            }
        }
    }
    select(&view, &active, true)?;
    remember(storage.as_ref(), &key, &active);
    // Editable grids sort the underlying UCI rows, not just displayed text.
    let grid = view.has_attribute("data-routes");
    if !grid {
        sort::restore(&view)?;
    }
    let container = view.clone();
    listen(&view, "click", move |event| {
        let Some(target) = event
            .target()
            .and_then(|node| node.dyn_into::<Element>().ok())
        else {
            return;
        };
        if !grid && let Ok(Some(th)) = target.closest("th[data-sortable-row]") {
            if sort::clicked(&th).is_ok()
                && container.has_attribute("data-routing")
                && let Some(headers) = th.parent_element()
            {
                let _ = sort::announce_sort(&headers);
            }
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
