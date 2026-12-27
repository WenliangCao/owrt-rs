//! Browser-only preferences and local search over server-authorized links.
use crate::listen;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    Document, Element, HtmlDialogElement, HtmlElement, HtmlInputElement, KeyboardEvent, Window,
};

pub(super) fn theme(window: &Window, root: Element) -> Result<(), JsValue> {
    let original = root.get_attribute("data-darkmode");
    let key = format!("luci.mode.{}", original.as_deref().unwrap_or("auto"));
    let store = window.local_storage().ok().flatten();
    let query = window.match_media("(prefers-color-scheme: dark)")?;
    let current = store.as_ref().and_then(|s| s.get_item(&key).ok().flatten());
    if let Some(v @ ("true" | "false")) = current.as_deref() {
        root.set_attribute("data-darkmode", v)?;
        root.set_attribute("data-local-mode", "")?;
    }
    if let Some(q) = query
        && original.is_none()
    {
        let media = q.clone();
        let html = root.clone();
        let update = move || {
            if !html.has_attribute("data-local-mode") {
                html.set_attribute(
                    "data-darkmode",
                    if media.matches() { "true" } else { "false" },
                )?;
            }
            Ok::<(), JsValue>(())
        };
        update()?;
        listen(&q, "change", move |_| {
            let _ = update();
        })?;
    }
    if let Some(button) = root.query_selector("#mode")? {
        let win = window.clone();
        listen(&button, "click", move |_| {
            let dark = root.get_attribute("data-darkmode").as_deref() != Some("true");
            let value = if dark { "true" } else { "false" };
            let default = original.as_deref().map_or_else(
                || {
                    win.match_media("(prefers-color-scheme: dark)")
                        .ok()
                        .flatten()
                        .is_some_and(|m| m.matches())
                },
                |v| v == "true",
            );
            let _ = root.set_attribute("data-darkmode", value);
            if dark == default {
                let _ = root.remove_attribute("data-local-mode");
                if let Some(s) = &store {
                    let _ = s.remove_item(&key);
                }
            } else {
                let _ = root.set_attribute("data-local-mode", "");
                if let Some(s) = &store {
                    let _ = s.set_item(&key, value);
                }
            }
        })?;
    }
    Ok(())
}

// A palette opened on the dashboard uses lease rows already rendered by
// this session. Do not fetch clients or store device identifiers across pages.
fn clients(doc: &Document) -> Result<(), JsValue> {
    let Some(group) = doc.get_element_by_id("find-clients") else {
        return Ok(());
    };
    while let Some(link) = group.query_selector("a")? {
        link.remove();
    }
    let rows = doc.query_selector_all("#dhcp-leases tr:not(.table-titles,.placeholder)")?;
    for i in 0..rows.length().min(6) {
        let Some(row) = rows.item(i).and_then(|n| n.dyn_into::<Element>().ok()) else {
            continue;
        };
        let Some(cell) = row.query_selector("[data-lease-name]")? else {
            continue;
        };
        let link = doc.create_element("a")?;
        let name = cell.text_content().unwrap_or_default();
        let ip = cell
            .next_element_sibling()
            .and_then(|n| n.text_content())
            .unwrap_or_default();
        let label = if name.is_empty() || name == "-" {
            &ip
        } else {
            &name
        };
        link.set_text_content(Some(label));
        link.set_attribute("href", &format!("#{}", row.id()))?;
        link.set_attribute("title", &ip)?;
        group.append_child(&link)?;
    }
    Ok(())
}

fn filter(root: &Element, query: &str) -> Result<(), JsValue> {
    let q = query.trim().to_lowercase();
    let links = root.query_selector_all("a")?;
    let mut any = false;
    for idx in 0..links.length() {
        let Some(link) = links
            .item(idx)
            .and_then(|n| n.dyn_into::<HtmlElement>().ok())
        else {
            continue;
        };
        let matches = link
            .text_content()
            .unwrap_or_default()
            .to_lowercase()
            .contains(&q)
            || link.get_attribute("href").is_some_and(|v| v.contains(&q))
            || link.title().to_lowercase().contains(&q);
        link.set_hidden(!matches);
        link.remove_attribute("data-pick")?;
        any |= matches;
    }
    let groups = root.query_selector_all("section")?;
    for i in 0..groups.length() {
        if let Some(section) = groups
            .item(i)
            .and_then(|n| n.dyn_into::<HtmlElement>().ok())
        {
            section.set_hidden(section.query_selector("a:not([hidden])")?.is_none());
        }
    }
    if let Some(empty) = root.query_selector("p")? {
        empty.dyn_into::<HtmlElement>()?.set_hidden(any);
    }
    Ok(())
}

fn wire_filter(input: HtmlInputElement, root: Element) -> Result<(), JsValue> {
    let field = input.clone();
    let list = root.clone();
    listen(&input, "input", move |_| {
        let _ = filter(&list, &field.value());
    })?;
    listen(&input, "keydown", move |ev| {
        let Some(key) = ev.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if !key.is_composing()
            && key.key() == "Escape"
            && let Ok(Some(dialog)) = root.closest("dialog[open]")
            && let Ok(dialog) = dialog.dyn_into::<HtmlDialogElement>()
        {
            ev.prevent_default();
            dialog.close();
            return;
        }
        if key.is_composing() || !matches!(key.key().as_str(), "ArrowDown" | "ArrowUp" | "Enter") {
            return;
        }
        ev.prevent_default();
        let Ok(links) = root.query_selector_all("a:not([hidden])") else {
            return;
        };
        let len = links.length();
        if len == 0 {
            return;
        }
        let link = |i| links.item(i).and_then(|n| n.dyn_into::<HtmlElement>().ok());
        let current = (0..len).find(|i| link(*i).is_some_and(|e| e.has_attribute("data-pick")));
        let i = match key.key().as_str() {
            "ArrowDown" => current.map_or(0, |v| (v + 1) % len),
            "ArrowUp" => (current.unwrap_or(0) + len - 1) % len,
            _ => {
                if let Some(a) = link(current.unwrap_or(0)) {
                    a.click();
                }
                return;
            }
        };
        if let Some(prev) = current.and_then(link) {
            let _ = prev.remove_attribute("data-pick");
        }
        if let Some(next) = link(i) {
            let _ = next.set_attribute("data-pick", "");
            next.scroll_into_view_with_bool(false);
        }
    })
}

pub(super) fn merge_tabs(doc: &Document) -> Result<(), JsValue> {
    // A plugin may add actions that exist in only one of these menus.
    // Hide the desktop copy only when every link is already in the header.
    if let (Some(top), Some(tabs)) = (
        doc.get_element_by_id("modules"),
        doc.get_element_by_id("tabmenu"),
    ) {
        let links = tabs.query_selector_all("a")?;
        let nav = top.query_selector_all("a")?;
        let target =
            |item: Option<web_sys::Node>| item?.dyn_into::<Element>().ok()?.get_attribute("href");
        if links.length() == nav.length()
            && (0..links.length()).all(|i| target(links.item(i)) == target(nav.item(i)))
        {
            tabs.set_attribute("data-duplicate", "")?;
        }
    }
    Ok(())
}

// A horizontal tab strip can be narrower than its selected child's right
// edge. Only move the strip, never the document or an outer dialog.
fn reveal_route_tab(doc: &Document) -> Result<(), JsValue> {
    if let Some(tab) = doc.query_selector("#tabmenu ul.tabs > li.active")?
        && let Some(strip) = tab.parent_element()
        && strip.scroll_width() > strip.client_width()
    {
        let offset =
            tab.get_bounding_client_rect().right() - strip.get_bounding_client_rect().right();
        if offset > 0.0 {
            strip.set_scroll_left(strip.scroll_left() + offset.ceil() as i32);
        }
    }
    Ok(())
}

pub(super) fn activate(doc: &Document) -> Result<(), JsValue> {
    let Some(dialog) = doc.get_element_by_id("palette") else {
        return Ok(());
    };
    let dialog = dialog.dyn_into::<HtmlDialogElement>()?;
    let get = |id| doc.get_element_by_id(id).ok_or(JsValue::NULL);
    let field = get("find")?.dyn_into::<HtmlInputElement>()?;
    let results = get("results")?;
    wire_filter(field.clone(), results.clone())?;
    if let Some(list) = doc.get_element_by_id("sections") {
        reveal_route_tab(doc)?;
        let field = get("filter-pages")?.dyn_into::<HtmlInputElement>()?;
        let menu = get("settings-list")?;
        wire_filter(field.clone(), menu.clone())?;
        // Keep the active route within the desktop pane. Do not scroll the
        // document when arriving at a deep link or a mobile directory.
        if let Some(active) = list.query_selector("a[aria-current]")? {
            let offset = active.get_bounding_client_rect().bottom()
                - menu.get_bounding_client_rect().bottom();
            if offset > 0.0 {
                menu.set_scroll_top(offset.ceil() as i32);
            }
            // Returning to the same form from the directory must preserve drafts.
            let window = doc.default_view().ok_or(JsValue::NULL)?;
            listen(&active, "click", move |e| {
                if list.matches(":target").unwrap_or(false) {
                    e.prevent_default();
                    let _ = window.location().set_hash("maincontent");
                }
            })?;
        }
        // Returning from a desktop filter (including after a resize) always
        // exposes the complete, server-authorized list on mobile.
        let owner = doc.clone();
        let window = doc.default_view().ok_or(JsValue::NULL)?;
        listen(&window, "hashchange", move |_| {
            if owner
                .query_selector("#sections:target")
                .ok()
                .flatten()
                .is_some()
            {
                field.set_value("");
                let _ = filter(&menu, "");
            } else {
                let _ = reveal_route_tab(&owner);
            }
        })?;
    }
    let panel = dialog.clone();
    listen(&dialog, "click", move |e| {
        // Anchor navigation within this document does not unload the dialog.
        if let Some(t) = e.target().and_then(|n| n.dyn_into::<Element>().ok())
            && (t.id() == "palette" || t.closest("a").ok().flatten().is_some())
        {
            panel.close();
        }
    })?;
    let owner = doc.clone();
    let open = move |console: bool| {
        if console {
            let _ = dialog.set_attribute("data-console", "");
        } else {
            let _ = dialog.remove_attribute("data-console");
            let _ = clients(&owner);
        }
        field.set_value("");
        let _ = filter(&results, "");
        results.set_scroll_top(0);
        if !dialog.open() {
            let _ = dialog.show_modal();
        }
        if !console {
            let _ = field.focus();
        }
    };
    for name in ["launcher", "search", "console-search"] {
        let show = open.clone();
        listen(get(name)?.as_ref(), "click", move |_| {
            show(name == "launcher")
        })?;
    }
    let view = doc.clone();
    listen(doc, "keydown", move |ev| {
        let Some(key) = ev.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if key.is_composing()
            || key.alt_key()
            || key.default_prevented()
            || view
                .query_selector(
                    "dialog[open],.modal-overlay-active,[data-peer-drawer]:not([hidden])",
                )
                .ok()
                .flatten()
                .is_some()
        {
            return;
        }
        let shortcut = (key.meta_key() || key.ctrl_key()) && key.key().eq_ignore_ascii_case("k");
        if !shortcut
            && (key.key() != "/"
                || key.ctrl_key()
                || key.meta_key()
                || view.active_element().is_some_and(|n| {
                    n.closest("input,select,textarea,[contenteditable]")
                        .ok()
                        .flatten()
                        .is_some()
                }))
        {
            return;
        }
        key.prevent_default();
        open(false);
    })?;
    let window = doc.default_view().ok_or(JsValue::NULL)?;
    listen(get("reload")?.as_ref(), "click", move |_| {
        let _ = window.location().reload();
    })
}
