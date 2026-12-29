//! Stable table ordering. Numeric IPs compare by octet/word, not by their
//! abbreviated text. Save only column and direction, never row contents.

use js_sys::{Array, Intl::Collator, Object, Reflect};
use std::cmp::Ordering;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlElement, Storage};

pub(super) fn numeric_order() -> Result<impl Fn(&JsValue, &JsValue) -> Ordering, JsValue> {
    let options = Object::new();
    Reflect::set(&options, &"numeric".into(), &JsValue::TRUE)?;
    let cmp = Collator::new(&Array::new(), &options).compare();
    Ok(move |a: &JsValue, b: &JsValue| {
        cmp.call2(&JsValue::UNDEFINED, a, b)
            .ok()
            .and_then(|v| v.as_f64())
            .and_then(|n| n.partial_cmp(&0.))
            .unwrap_or(Ordering::Equal)
    })
}

fn ipv4(addr: Ipv4Addr) -> String {
    let [a, b, c, d] = addr.octets();
    format!("{a:03}{b:03}{c:03}{d:03}")
}

pub(super) fn key(text: &str) -> String {
    let text = text.trim();
    let (addr, mask) = text
        .split_once('/')
        .map_or((text, None), |(s, m)| (s, Some(m)));
    match addr.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            let suffix = mask
                .and_then(|s| s.parse().ok())
                .map(ipv4)
                .unwrap_or_else(|| {
                    format!(
                        "{:02}",
                        mask.and_then(|s| s.parse::<u8>().ok()).unwrap_or(32)
                    )
                });
            format!("{}{suffix}", ipv4(ip))
        }
        Ok(IpAddr::V6(ip)) => {
            let suffix = mask
                .and_then(|s| s.parse::<Ipv6Addr>().ok())
                .map(|m| format!("{:032x}", m.to_bits()))
                .unwrap_or_else(|| {
                    format!(
                        "{:02x}",
                        mask.and_then(|s| s.parse::<u8>().ok()).unwrap_or(128)
                    )
                });
            format!("{:032x}{suffix}", ip.to_bits())
        }
        Err(_) => time(text).unwrap_or_else(|| text.to_owned()),
    }
}

fn time(text: &str) -> Option<String> {
    let (days, rest) = text.split_once("d ").unwrap_or(("0", text));
    let (hours, rest) = rest.split_once("h ")?;
    let (mins, rest) = rest.split_once("m ")?;
    let [d, h, m, s] =
        [days, hours, mins, rest.strip_suffix('s')?].map(|part| part.parse::<u64>().ok());
    Some(format!("{:05}{:02}{:02}{:02}", d?, h?, m?, s?))
}

fn store() -> Option<Storage> {
    web_sys::window()?.session_storage().ok()?
}

fn id(table: &Element) -> Option<String> {
    let name = table
        .get_attribute("id")
        .or_else(|| table.get_attribute("data-sort-key"))?;
    (!name.is_empty()).then(|| format!("luci-rs.sort.{name}"))
}

fn apply(table: &Element, col: u32, desc: bool) -> Result<(), JsValue> {
    let headers = table.query_selector_all("th")?;
    if col >= headers.length() {
        return Ok(());
    }
    for i in 0..headers.length() {
        if let Some(cell) = headers.item(i).and_then(|c| c.dyn_into::<Element>().ok()) {
            if i == col {
                if !cell.has_attribute("data-sortable-row") {
                    return Ok(());
                }
                cell.set_attribute("data-sort-direction", if desc { "desc" } else { "asc" })?;
            } else {
                cell.remove_attribute("data-sort-direction")?;
            }
        }
    }
    let nodes = table.query_selector_all("tr:not(.table-titles):not(.placeholder)")?;
    // UITable sorts tuple-valued cells as String([raw, label]).
    // Equal byte counts therefore still compare their packet counts.
    let pairs = table.has_attribute("data-sort-pairs");
    let mut data = Vec::new();
    for i in 0..nodes.length() {
        if let Some(row) = nodes.item(i).and_then(|r| r.dyn_into::<Element>().ok()) {
            let value = row
                .children()
                .item(col)
                .and_then(|cell| cell.dyn_into::<HtmlElement>().ok())
                .map(|v| match v.get_attribute("data-value") {
                    Some(n) if pairs => format!("{n},{}", v.text_content().unwrap_or_default()),
                    Some(n) => n,
                    None => v.inner_text(),
                })
                .unwrap_or_default();
            data.push((JsValue::from_str(&key(&value)), row));
        }
    }
    let compare = numeric_order()?;
    data.sort_by(|(a, _), (b, _)| {
        let order = compare(a, b);
        if desc { order.reverse() } else { order }
    });
    for (i, (_, row)) in data.into_iter().enumerate() {
        let classes = row.class_list();
        classes.remove_2("cbi-rowstyle-1", "cbi-rowstyle-2")?;
        classes.add_1(if i % 2 == 0 {
            "cbi-rowstyle-1"
        } else {
            "cbi-rowstyle-2"
        })?;
        if let Some(body) = row.parent_element() {
            body.append_child(&row)?;
        }
    }
    Ok(())
}

/// A transient table (e.g. a scan dialog) owns its order only as long
/// as its headers exist. Do not create a session-storage preference.
pub(super) fn refresh_rows(table: &Element) -> Result<(), JsValue> {
    let headers = table.query_selector_all("th")?;
    for col in 0..headers.length() {
        if let Some(cell) = headers
            .item(col)
            .and_then(|node| node.dyn_into::<Element>().ok())
            && let Some(direction) = cell.get_attribute("data-sort-direction")
        {
            return apply(table, col, direction == "desc");
        }
    }
    Ok(())
}

pub(super) fn announce_sort(headers: &Element) -> Result<(), JsValue> {
    for i in 0..headers.children().length() {
        let th = headers.children().item(i).ok_or(JsValue::NULL)?;
        match th.get_attribute("data-sort-direction").as_deref() {
            Some("asc") => th.set_attribute("aria-sort", "ascending")?,
            Some("desc") => th.set_attribute("aria-sort", "descending")?,
            _ => th.remove_attribute("aria-sort")?,
        }
    }
    Ok(())
}

pub(super) fn clicked(header: &Element) -> Result<(), JsValue> {
    let Some(table) = header.closest("table")? else {
        return Ok(());
    };
    let headers = table.query_selector_all("th")?;
    let Some(col) = (0..headers.length()).find(|i| header.is_same_node(headers.item(*i).as_ref()))
    else {
        return Ok(());
    };
    let desc = header.get_attribute("data-sort-direction").as_deref() == Some("asc");
    apply(&table, col, desc)?;
    if let Some(store) = store()
        && let Some(key) = id(&table)
    {
        let _ = store.set_item(&key, &format!("{col}:{desc}"));
    }
    Ok(())
}

pub(super) fn restore(view: &Element) -> Result<(), JsValue> {
    let Some(storage) = store() else {
        return Ok(());
    };
    let tables = view.query_selector_all("table[id],table[data-sort-key]")?;
    for i in 0..tables.length() {
        if let Some(table) = tables.item(i).and_then(|v| v.dyn_into::<Element>().ok())
            && let Some(key) = id(&table)
            && let Ok(Some(entry)) = storage.get_item(&key)
            && let Some((a, b)) = entry.split_once(':')
            && let (Ok(col), Ok(desc)) = (a.parse(), b.parse())
        {
            apply(&table, col, desc)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_keys_preserve_address_and_lease_order() {
        assert!(key("192.0.2.9") < key("192.0.2.100"));
        assert!(key("2001:db8::2/128") < key("2001:db8::10/128"));
        assert!(key("23h 59m 59s") < key("1d 0h 0m 0s"));
        assert_eq!(key("2001:db8::01"), key("2001:db8::1"));
        assert_eq!(key("not/a/prefix"), "not/a/prefix");
    }
}
