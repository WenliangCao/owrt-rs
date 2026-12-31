use crate::listen;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    Document, Element, HtmlDialogElement, HtmlElement, HtmlInputElement, KeyboardEvent, Window,
};

fn get(doc: &Document, id: &str) -> Result<Element, JsValue> {
    doc.get_element_by_id(id).ok_or(JsValue::NULL)
}

fn colors(window: &Window, doc: &Document) -> Result<(), JsValue> {
    let root = doc.document_element().ok_or(JsValue::NULL)?;
    let default = root.get_attribute("data-darkmode");
    let key = format!("lxinwrt.mode.{}", default.as_deref().unwrap_or("auto"));
    let storage = window.local_storage().ok().flatten();
    let query = window.match_media("(prefers-color-scheme: dark)")?;
    let media = query.clone();
    let preferred = move || {
        default.as_deref().map_or_else(
            || media.as_ref().is_some_and(|item| item.matches()),
            |mode| mode == "true",
        )
    };
    let stored = storage
        .as_ref()
        .and_then(|store| store.get_item(&key).ok().flatten())
        .and_then(|value| value.parse::<bool>().ok());
    root.set_attribute(
        "data-darkmode",
        &stored.unwrap_or_else(&preferred).to_string(),
    )?;
    if stored.is_some() {
        root.set_attribute("data-local-mode", "")?;
    }
    if let Some(query) = query {
        let html = root.clone();
        let system = preferred.clone();
        listen(&query, "change", move |_| {
            if !html.has_attribute("data-local-mode") {
                let _ = html.set_attribute("data-darkmode", &system().to_string());
            }
        })?;
    }
    listen(get(doc, "lx-mode")?.as_ref(), "click", move |_| {
        let dark = root.get_attribute("data-darkmode").as_deref() != Some("true");
        let local = dark != preferred();
        let _ = root.set_attribute("data-darkmode", &dark.to_string());
        let _ = root.toggle_attribute_with_force("data-local-mode", local);
        if let Some(store) = &storage {
            if local {
                let _ = store.set_item(&key, &dark.to_string());
            } else {
                let _ = store.remove_item(&key);
            }
        }
    })
}

fn sidebar(window: &Window, doc: &Document, nav: Element) -> Result<(), JsValue> {
    let drawer = get(doc, "lx-drawer")?.dyn_into::<HtmlDialogElement>()?;
    let toggle = get(doc, "lx-fold")?;
    let storage = window.local_storage().ok().flatten();
    let key = "lxinwrt.collapsed";
    let compact = storage
        .as_ref()
        .and_then(|store| store.get_item(key).ok().flatten())
        .as_deref()
        == Some("1");
    let rail = nav.clone();
    let fold = move |collapsed: bool| -> Result<(), JsValue> {
        rail.toggle_attribute_with_force("data-compact", collapsed)?;
        let label = toggle
            .get_attribute(if collapsed {
                "data-expand"
            } else {
                "data-fold"
            })
            .ok_or(JsValue::NULL)?;
        toggle.set_attribute("aria-label", &label)?;
        toggle.set_attribute("title", &label)?;
        toggle.set_attribute("aria-expanded", if collapsed { "false" } else { "true" })
    };
    fold(compact)?;
    let rail = nav.clone();
    listen(&nav, "click", move |event| {
        let Some(target) = event
            .target()
            .and_then(|node| node.dyn_into::<Element>().ok())
        else {
            return;
        };
        let compact = rail.has_attribute("data-compact");
        if compact
            && let Ok(Some(group)) = target.closest("summary")
            && rail.matches("body > nav").unwrap_or(false)
        {
            event.prevent_default();
            if let Some(details) = group.parent_element() {
                let _ = details.set_attribute("open", "");
            }
        } else if target.closest("#lx-fold").ok().flatten().is_none() {
            return;
        }
        let _ = fold(!compact);
        if let Some(store) = &storage {
            let _ = store.set_item(key, if compact { "0" } else { "1" });
        }
    })?;
    let viewport = window
        .match_media("(max-width: 860px)")?
        .ok_or(JsValue::NULL)?;
    let mobile = viewport.clone();
    let panel = drawer.clone();
    let layout = move || -> Result<(), JsValue> {
        if mobile.matches() {
            panel.append_child(&nav)?;
        } else {
            if panel.open() {
                panel.close();
            }
            panel.after_with_node_1(&nav)?;
        }
        Ok(())
    };
    layout()?;
    listen(&viewport, "change", move |_| {
        let _ = layout();
    })?;
    let panel = drawer.clone();
    listen(get(doc, "lx-menu")?.as_ref(), "click", move |_| {
        let _ = panel.show_modal();
    })?;
    let panel = drawer.clone();
    listen(&drawer, "click", move |event| {
        if let Some(target) = event
            .target()
            .and_then(|node| node.dyn_into::<Element>().ok())
            && (target.id() == "lx-drawer"
                || target.closest("#lx-close,a").ok().flatten().is_some())
        {
            panel.close();
        }
    })
}

fn select(list: &Element, key: &str) -> Result<(), JsValue> {
    let links = list.query_selector_all("a:not([hidden])")?;
    let len = links.length();
    let item = |index| {
        links
            .item(index)
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
    };
    let active =
        (0..len).find(|index| item(*index).is_some_and(|link| link.has_attribute("data-selected")));
    if let Some(previous) = active.and_then(item) {
        previous.remove_attribute("data-selected")?;
    }
    if let Some(empty) = list.query_selector("p")? {
        empty.toggle_attribute_with_force("hidden", len != 0)?;
    }
    if len == 0 {
        return Ok(());
    }
    let index = match key {
        "ArrowDown" => (active.unwrap_or(0) + 1) % len,
        "ArrowUp" => (active.unwrap_or(0) + len - 1) % len,
        "Enter" => active.unwrap_or(0),
        _ => 0,
    };
    if let Some(next) = item(index) {
        next.set_attribute("data-selected", "")?;
        if key == "Enter" {
            next.click();
        } else if next.offset_top() < list.scroll_top()
            || next.offset_top() + next.offset_height() > list.scroll_top() + list.client_height()
        {
            list.set_scroll_top(next.offset_top() - list.client_height() / 2);
        }
    }
    Ok(())
}

fn palette(doc: &Document) -> Result<(), JsValue> {
    let dialog = get(doc, "lx-palette")?.dyn_into::<HtmlDialogElement>()?;
    let field = get(doc, "lx-query")?.dyn_into::<HtmlInputElement>()?;
    let results = get(doc, "lx-results")?;
    let links = results.query_selector_all("a")?;
    let mut pages = Vec::new();
    for index in 0..links.length() {
        let link = links
            .item(index)
            .ok_or(JsValue::NULL)?
            .dyn_into::<HtmlElement>()?;
        let title = link.text_content().unwrap_or_default();
        let path = link.get_attribute("href").unwrap_or_default();
        pages.push((link, format!("{title} {path}").to_lowercase()));
    }
    let input = field.clone();
    let list = results.clone();
    let filter = move || {
        let query = input.value().to_lowercase();
        for (link, title) in &pages {
            link.set_hidden(!query.split_whitespace().all(|term| title.contains(term)));
            let _ = link.remove_attribute("data-selected");
        }
        list.set_scroll_top(0);
        let _ = select(&list, "");
    };
    let update = filter.clone();
    listen(&field, "input", move |_| update())?;
    listen(&field, "keydown", move |event| {
        if let Some(key) = event.dyn_ref::<KeyboardEvent>()
            && !key.is_composing()
            && matches!(key.key().as_str(), "ArrowUp" | "ArrowDown" | "Enter")
        {
            key.prevent_default();
            let _ = select(&results, &key.key());
        }
    })?;
    let panel = dialog.clone();
    listen(&dialog, "click", move |event| {
        if let Some(target) = event
            .target()
            .and_then(|node| node.dyn_into::<Element>().ok())
            && (target.id() == "lx-palette" || target.closest("a").ok().flatten().is_some())
        {
            panel.close();
        }
    })?;
    let open = move || {
        field.set_value("");
        let _ = dialog.show_modal();
        filter();
        let _ = field.focus();
    };
    let show = open.clone();
    listen(get(doc, "lx-search")?.as_ref(), "click", move |_| show())?;
    let owner = doc.clone();
    listen(doc, "keydown", move |event| {
        let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if !key.is_composing()
            && !key.alt_key()
            && !key.shift_key()
            && key.ctrl_key() != key.meta_key()
            && key.key().eq_ignore_ascii_case("k")
            && !key.default_prevented()
            && owner
                .query_selector("dialog[open],.modal-overlay-active")
                .ok()
                .flatten()
                .is_none()
        {
            key.prevent_default();
            open();
        }
    })
}

pub(super) fn install(window: &Window, doc: &Document) -> Result<(), JsValue> {
    colors(window, doc)?;
    if let Some(nav) = doc.get_element_by_id("lx-sidebar") {
        sidebar(window, doc, nav)?;
        palette(doc)?;
    }
    Ok(())
}
