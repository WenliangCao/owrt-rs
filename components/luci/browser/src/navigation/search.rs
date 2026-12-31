//! Search only routes authorized by the server and leases in this document.
use crate::listen;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlDialogElement, HtmlElement, HtmlInputElement, KeyboardEvent};

// Same result, suggestion and recent-page counts as the reference panel.
const LIMIT: usize = 32;
const SUGGESTIONS: usize = 6;
const RECENT: usize = 8;
const HISTORY: &str = "luci.search.pages";

fn get(doc: &Document, id: &str) -> Result<HtmlElement, JsValue> {
    Ok(doc.get_element_by_id(id).ok_or(JsValue::NULL)?.dyn_into()?)
}

#[derive(PartialEq)]
struct Entry {
    href: String,
    label: String,
    extra: String,
}

fn pages(doc: &Document) -> Result<Vec<Entry>, JsValue> {
    let links = doc.query_selector_all("#common a, #search-pages a")?;
    Ok((0..links.length())
        .filter_map(|i| {
            let link = links.item(i)?.dyn_into::<HtmlElement>().ok()?;
            Some(Entry {
                href: link.get_attribute("href")?,
                label: link.text_content()?,
                extra: link.title(),
            })
        })
        .collect())
}

fn leases(doc: &Document) -> Result<impl Iterator<Item = Entry>, JsValue> {
    let hosts = doc
        .get_element_by_id("find-clients")
        .and_then(|group| group.get_attribute("data-hosts"))
        .and_then(|s| crate::json::parse(&s).ok());
    let rows = match hosts {
        Some(crate::json::Json::Array(rows)) => rows,
        _ => Vec::new(),
    };
    Ok(rows.into_iter().filter_map(|row| {
        let field = |key| {
            row.get(key)
                .and_then(crate::json::Json::as_str)
                .unwrap_or_default()
        };
        let mac = field("mac");
        if mac.is_empty() {
            return None;
        }
        let address = if field("ip").is_empty() {
            row.get("ip6")
                .and_then(crate::json::Json::as_array)
                .and_then(|items| items.first())
                .and_then(crate::json::Json::as_str)
                .unwrap_or_default()
        } else {
            field("ip")
        };
        let name = field("name");
        let label = if name.is_empty() {
            if address.is_empty() { mac } else { address }
        } else {
            name
        };
        Some(Entry {
            href: format!("#client-{mac}"),
            label: label.to_owned(),
            extra: format!("{address} {mac}"),
        })
    }))
}

// Revalidate the selected lease against the latest complete snapshot.
fn current_lease(rows: impl Iterator<Item = Entry>, label: &str, extra: &str) -> Option<String> {
    let mut matching = rows.filter(|r| r.label == label && r.extra == extra);
    let first = matching.next()?;
    matching.next().is_none().then_some(first.href)
}

fn reveal_lease(doc: &Document, link: &Element, field: &HtmlInputElement) -> Result<(), JsValue> {
    let label = link
        .query_selector("span")?
        .and_then(|e| e.text_content())
        .ok_or(JsValue::NULL)?;
    let extra = link.get_attribute("title").unwrap_or_default();
    let Some(href) = current_lease(leases(doc)?, &label, &extra) else {
        reset(doc)?;
        update(doc, &field.value())?;
        return field.focus();
    };
    let mac = href.strip_prefix("#client-").ok_or(JsValue::NULL)?;
    for id in ["palette", "console"] {
        get(doc, id)?.dyn_into::<HtmlDialogElement>()?.close();
    }
    link.set_attribute("data-deck-client", mac)
}

// A route may have both a module title and an installed menu caption. Keep
// the better matching caption, with menu order breaking ties. Never cap the
// input at the six lease suggestions or omit a match beyond the first screen.
fn matches(items: impl IntoIterator<Item = Entry>, query: &str, limit: usize) -> Vec<Entry> {
    let mut ranked: Vec<(u8, Entry)> = Vec::new();
    for item in items {
        let label = item.label.to_lowercase();
        let other = format!("{} {}", item.extra, item.href).to_lowercase();
        if !query
            .split_whitespace()
            .all(|part| label.contains(part) || other.contains(part))
        {
            continue;
        }
        let score = if label == query {
            0
        } else if label.starts_with(query) {
            1
        } else if label.contains(query) {
            2
        } else {
            3
        };
        if let Some(index) = ranked.iter().position(|(_, prior)| prior.href == item.href) {
            if ranked[index].0 <= score {
                continue;
            }
            ranked.remove(index);
        }
        let at = ranked.partition_point(|(old, _)| *old <= score);
        if at < limit {
            ranked.insert(at, (score, item));
            ranked.truncate(limit);
        }
    }
    ranked.into_iter().map(|(_, item)| item).collect()
}

// Treat browser storage only as an ordering hint. Names, addresses, and
// targets never originate there, even after an ACL or menu change.
fn recent<'a>(menu: &'a [Entry], history: &str, first: Option<&str>) -> Vec<&'a Entry> {
    let mut items = Vec::new();
    for href in first.into_iter().chain(history.lines().take(RECENT)) {
        if !href.starts_with("/cgi-bin/luci/admin/") || href.contains(['\r', '\n']) {
            continue;
        }
        if let Some(page) = menu.iter().find(|p| p.href == href)
            && !items.contains(&page)
        {
            items.push(page);
            if items.len() == RECENT {
                break;
            }
        }
    }
    items
}

fn clear_links(parent: &Element) -> Result<(), JsValue> {
    while let Some(item) = parent.query_selector("a")? {
        item.remove();
    }
    Ok(())
}

fn draw(
    doc: &Document,
    parent: &Element,
    item: &Entry,
    symbol: &str,
    index: Option<usize>,
) -> Result<(), JsValue> {
    let link = doc.create_element("a")?;
    link.set_attribute("href", &item.href)?;
    if !item.extra.is_empty() {
        link.set_attribute("title", &item.extra)?;
    }
    let icon = get(doc, symbol)?
        .clone_node_with_deep(true)?
        .dyn_into::<Element>()?;
    icon.remove_attribute("id")?;
    link.append_child(&icon)?;
    let caption = doc.create_element("span")?;
    caption.set_text_content(Some(&item.label));
    link.append_child(&caption)?;
    if let Some(i) = index {
        link.set_id(&format!("hit-{i}"));
        link.set_attribute("role", "option")?;
        link.set_attribute("aria-selected", "false")?;
        link.set_attribute("tabindex", "-1")?;
    }
    parent.append_child(&link)?;
    Ok(())
}

fn history(doc: &Document, first: Option<&str>) -> Result<(), JsValue> {
    let list = get(doc, "recent")?;
    if first.is_none() {
        clear_links(&list)?;
        list.set_hidden(true);
    }
    let Some(storage) = doc.default_view().ok_or(JsValue::NULL)?.session_storage()? else {
        return Ok(());
    };
    let saved = storage.get_item(HISTORY)?.unwrap_or_default();
    if saved.is_empty() && first.is_none() {
        return Ok(());
    }
    let menu = pages(doc)?;
    let items = recent(&menu, &saved, first);
    if first.is_none() {
        list.set_hidden(items.is_empty());
        for item in &items {
            draw(doc, &list, item, "recent-symbol", None)?;
        }
    }
    let value = items
        .iter()
        .map(|e| e.href.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if value.is_empty() {
        storage.remove_item(HISTORY)
    } else if saved != value {
        storage.set_item(HISTORY, &value)
    } else {
        Ok(())
    }
}

pub(super) fn reset(doc: &Document) -> Result<(), JsValue> {
    let _ = history(doc, None); // Search still works when storage is denied.
    let group = get(doc, "find-clients")?;
    clear_links(&group)?;
    for item in leases(doc)?.take(SUGGESTIONS) {
        draw(doc, &group, &item, "lease-symbol", None)?;
    }
    group.set_hidden(group.query_selector("a")?.is_none());
    update(doc, "")
}

fn select(doc: &Document, next: &Element, reveal: bool) -> Result<(), JsValue> {
    if let Some(old) = doc.query_selector("#matches [aria-selected=true]")? {
        if &old == next {
            return Ok(());
        }
        old.set_attribute("aria-selected", "false")?;
    }
    next.set_attribute("aria-selected", "true")?;
    get(doc, "find")?.set_attribute("aria-activedescendant", &next.id())?;
    if reveal {
        let view = get(doc, "results")?;
        let bounds = view.get_bounding_client_rect();
        let row = next.get_bounding_client_rect();
        let delta = (row.top() - bounds.top()).min(0.0) + (row.bottom() - bounds.bottom()).max(0.0);
        view.set_scroll_top(view.scroll_top() + delta.round() as i32);
    }
    Ok(())
}

fn update(doc: &Document, raw: &str) -> Result<(), JsValue> {
    let query = raw.trim().to_lowercase();
    let view = get(doc, "results")?;
    view.set_scroll_top(0);
    get(doc, "find-clear")?.set_hidden(raw.is_empty());
    get(doc, "find")?.remove_attribute("aria-activedescendant")?;
    let list = get(doc, "matches")?;
    clear_links(&list)?;
    let status = get(doc, "result-count")?;
    let empty = get(doc, "no-results")?;
    if query.is_empty() {
        view.remove_attribute("data-searching")?;
        list.set_hidden(true);
        empty.set_hidden(true);
        status.set_text_content(status.get_attribute("data-keys").as_deref());
        return Ok(());
    }
    view.set_attribute("data-searching", "")?;
    let routes = matches(pages(doc)?, &query, LIMIT);
    let devices = matches(leases(doc)?, &query, LIMIT - routes.len());
    let count = routes.len() + devices.len();
    let text = status
        .get_attribute("data-text")
        .unwrap_or_default()
        .replace("{}", &count.to_string());
    status.set_text_content(Some(&text));
    list.set_hidden(count == 0);
    empty.set_hidden(count != 0);
    if count == 0 {
        let label = empty.query_selector("b")?.ok_or(JsValue::NULL)?;
        label.set_text_content(Some(
            &label
                .get_attribute("data-text")
                .unwrap_or_default()
                .replace("{}", raw.trim()),
        ));
        return Ok(());
    }
    let mut i = 0;
    for (group, items, icon) in [
        (list.first_element_child(), routes, "page-symbol"),
        (list.last_element_child(), devices, "lease-symbol"),
    ] {
        let group = group.ok_or(JsValue::NULL)?.dyn_into::<HtmlElement>()?;
        group.set_hidden(items.is_empty());
        for item in &items {
            draw(doc, &group, item, icon, Some(i))?;
            i += 1;
        }
    }
    if let Some(first) = list.query_selector("a")? {
        select(doc, &first, false)?;
    }
    Ok(())
}
fn move_selection(doc: &Document, key: &str) -> Result<(), JsValue> {
    let links = doc.query_selector_all("#matches a")?;
    let len = links.length();
    if len == 0 {
        return Ok(());
    }
    let get_link = |i| links.item(i).and_then(|n| n.dyn_into::<HtmlElement>().ok());
    let current = (0..len)
        .find(|i| {
            get_link(*i)
                .is_some_and(|e| e.get_attribute("aria-selected").as_deref() == Some("true"))
        })
        .unwrap_or(0);
    let index = match key {
        "ArrowDown" => (current + 1) % len,
        "ArrowUp" => (current + len - 1) % len,
        _ => current,
    };
    let link = get_link(index).ok_or(JsValue::NULL)?;
    if key == "Enter" {
        link.click();
    } else {
        select(doc, &link, true)?;
    }
    Ok(())
}

pub(super) fn install(doc: &Document, field: &HtmlInputElement) -> Result<(), JsValue> {
    let owner = doc.clone();
    let input = field.clone();
    listen(field, "input", move |_| {
        let _ = update(&owner, &input.value());
    })?;
    let owner = doc.clone();
    listen(field, "keydown", move |event| {
        let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if !key.is_composing() && matches!(key.key().as_str(), "Enter" | "ArrowUp" | "ArrowDown") {
            event.prevent_default();
            let _ = move_selection(&owner, &key.key());
        }
    })?;
    for id in ["forget", "find-clear"] {
        let owner = doc.clone();
        let input = field.clone();
        listen(get(doc, id)?.as_ref(), "click", move |_| {
            if id == "forget" {
                if let Some(storage) = owner
                    .default_view()
                    .and_then(|w| w.session_storage().ok().flatten())
                {
                    let _ = storage.remove_item(HISTORY);
                }
                let _ = history(&owner, None);
            } else {
                input.set_value("");
                let _ = update(&owner, "");
            }
            let _ = input.focus();
        })?;
    }
    let owner = doc.clone();
    listen(get(doc, "matches")?.as_ref(), "pointermove", move |event| {
        if let Some(link) = event
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .and_then(|t| t.closest("a").ok().flatten())
        {
            let _ = select(&owner, &link, false);
        }
    })?;
    for id in ["results", "console-groups"] {
        let owner = doc.clone();
        let input = field.clone();
        listen(get(doc, id)?.as_ref(), "click", move |event| {
            if let Some(link) = event
                .target()
                .and_then(|t| t.dyn_into::<Element>().ok())
                .and_then(|t| t.closest("a").ok().flatten())
                && let Some(href) = link.get_attribute("href")
            {
                if href.starts_with("#client-") {
                    event.prevent_default();
                    let _ = link.remove_attribute("data-deck-client");
                    let _ = reveal_lease(&owner, &link, &input);
                } else if !href.starts_with('#') {
                    let _ = history(&owner, Some(&href));
                }
            }
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(path: &str, label: &str, extra: &str) -> Entry {
        Entry {
            href: format!("/cgi-bin/luci/admin/{path}"),
            label: label.into(),
            extra: extra.into(),
        }
    }

    #[test]
    fn ranks_across_installed_titles_paths_and_terms_before_limiting() {
        let pages = || {
            [
                page("network/dns", "DNS settings", "域名"),
                page("system/a", "DNS proxy", "Resolver"),
                page("network/dns", "DNS", "自定义 DNS"),
                page("status/log", "Logs", "resolver"),
            ]
        };
        let results = matches(pages(), "dns", 2);
        assert_eq!(
            results.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(),
            ["DNS", "DNS proxy"]
        );
        assert_eq!(matches(pages(), "自定义   network", LIMIT).len(), 1);
        assert_eq!(matches(pages(), "resolver", LIMIT).len(), 2);
        assert!(matches(pages(), "dns log", LIMIT).is_empty());
        assert!(matches(pages(), "dns", 0).is_empty());
    }

    #[test]
    fn follows_a_lease_across_reordering_but_not_address_reuse() {
        let lease = |index: usize, label: &str| Entry {
            href: format!("#dhcpv4-{index}"),
            label: label.into(),
            extra: "192.0.2.30".into(),
        };
        let find = |rows: Vec<Entry>| current_lease(rows.into_iter(), "lab", "192.0.2.30");
        assert_eq!(
            find(vec![lease(0, "other"), lease(2, "lab")]).as_deref(),
            Some("#dhcpv4-2")
        );
        assert_eq!(find(vec![lease(0, "other")]), None);
        assert_eq!(find(vec![lease(1, "lab"), lease(2, "lab")]), None);
        assert_eq!(find(vec![]), None);
    }

    #[test]
    fn history_only_uses_current_visible_pages_and_never_creates_a_link() {
        let menu = [
            page("network/dns", "DNS", ""),
            page("system/system", "System", ""),
            Entry {
                href: "#dhcpv4-2".into(),
                label: "lease".into(),
                extra: String::new(),
            },
        ];
        let old = "/cgi-bin/luci/admin/network/dns\n/cgi-bin/luci/admin/removed\n#dhcpv4-2\n/cgi-bin/luci/admin/system/system\nhttps://example.org";
        let items = recent(&menu, old, Some(&menu[1].href));
        assert_eq!(
            items.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(),
            ["System", "DNS"]
        );
        assert!(recent(&[], old, None).is_empty());
    }
}
