//! Refresh the two lease tables independently of the pending UCI form.
//! Alias and vendor hints are fixed at load time as in the original page.
mod ledger;
use super::{Editor, Poll, attr, child, poll_reply, status, widgets::items};
use crate::{
    check::{
        self,
        dhcp::{self, Pool},
    },
    html::{escape, uptime},
    sort,
    value::Value,
};
use js_sys::{JSON, Object};
use std::{fmt::Write as _, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, Window};

fn parsed(view: &Element, key: &str) -> Result<Value, JsValue> {
    Ok(Value(JSON::parse(&attr(view, key)?)?))
}

pub(super) fn check_row(
    page: &Editor,
    panel: &Element,
    row: &Value,
) -> Result<Option<String>, JsValue> {
    if attr(panel, "data-kind")? != "host" {
        return Ok(None);
    }
    let assigned = row.get("ip").raw();
    let macs: Vec<_> = row.get("mac").items().map(|m| m.raw()).collect();
    if macs.is_empty() && !row.get("name").truthy() {
        return Ok(Some(
            page.tr("One of hostname or MAC address must be specified!"),
        ));
    }
    for mac in &macs {
        if let Some(error) = dhcp::invalid("host", "mac", mac) {
            return Ok(Some(format!(
                "{}{}{mac}",
                page.tr(error),
                page.tr("; invalid MAC: ")
            )));
        }
    }
    let id = panel.get_attribute("data-edit");
    let stored = parsed(&page.view, "data-values")?;
    let ip = check::ipv4(&assigned);
    for sid in Object::keys(stored.0.dyn_ref::<Object>().ok_or(JsValue::NULL)?).iter() {
        let Some(key) = sid.as_string() else { continue };
        if id.as_ref() == Some(&key) {
            continue;
        }
        let old = stored.get(&key);
        if !old.get("mac").is_list() {
            continue;
        }
        for mac in old.get("mac").items() {
            let value = mac.raw();
            if macs.iter().any(|m| m.eq_ignore_ascii_case(&value)) {
                return Ok(Some(page.tr("The MAC address %h is already used by another static lease in the same DHCP pool").replace("%h",&value)));
            }
        }
        if ip.is_some() && old.get("ip").raw() == assigned {
            return Ok(Some(
                page.tr("The IP address %h is already used by another static lease")
                    .replace("%h", &assigned),
            ));
        }
    }
    if let Some(addr) = ip
        && !parsed(&page.view, "data-pools")?
            .items()
            .filter_map(|p| {
                let (base, bits) = p.pair()?;
                Pool::new(&base.raw(), bits.number() as u8)
            })
            .any(|pool| pool.contains(addr))
    {
        return Ok(Some(
            page.tr("The IP address is outside of any DHCP pool address range"),
        ));
    }
    Ok(None)
}

fn host(lease: &Value, hints: &Value, v6: bool) -> String {
    let name = lease.get("hostname").text();
    let mut alias = hints.get("0").text();
    if v6 && alias.is_empty() {
        alias = hints.get("1").text()
    }
    if !name.is_empty() {
        if alias.is_empty() || alias == name || v6 && alias == lease.get("ip6addr").text() {
            name
        } else {
            format!("{name} ({alias})")
        }
    } else if v6 && !alias.is_empty() {
        alias
    } else {
        "-".to_owned()
    }
}

fn cells(page: &Editor, row: &Value, hints: &Value, v6: bool, interface: bool) -> Vec<String> {
    let mut columns = Vec::with_capacity(7);
    let optional = |name: &str| {
        let item = row.get(name);
        if item.truthy() {
            item.text()
        } else {
            "-".into()
        }
    };
    if interface {
        columns.push(optional("interface"))
    }
    let mac = row.get("macaddr");
    let alias = hints.get(&mac.raw());
    columns.push(host(row, &alias, v6));
    if v6 {
        let addrs = row.get("ip6addrs");
        columns.push(if addrs.is_list() {
            addrs
                .items()
                .map(|v| v.text())
                .collect::<Vec<_>>()
                .join("<br>")
        } else {
            row.get("ip6addr").text()
        });
        columns.push(row.get("duid").text());
        columns.push(row.get("iaid").text());
    } else {
        columns.push(row.get("ipaddr").text());
        let vendor = alias.get("2").text();
        columns.push(if vendor.is_empty() {
            mac.text()
        } else {
            format!("{} ({vendor})", mac.text())
        });
        columns.push(optional("duid"));
        columns.push(optional("iaid"));
    }
    let expires = row.get("expires");
    let label = |key: &str| format!("<em>{}</em>", escape(&page.tr(key)));
    columns.push(if expires.0.as_bool() == Some(false) {
        label("unlimited")
    } else if expires.0.as_f64().is_none() {
        label("Unknown")
    } else if expires.number() <= 0.0 {
        label("expired")
    } else {
        uptime(expires.number() as i64)
    });
    columns
}

fn update(page: &Editor, hints: &Value, reply: &Value) -> Result<(), JsValue> {
    for table in items(&page.view, "table[data-leases]")? {
        let v6 = attr(&table, "data-leases")? == "dhcpv6";
        let iface = attr(&table, "data-interface")? == "true";
        let leases = reply.get(if v6 { "dhcp6_leases" } else { "dhcp_leases" });
        let headers: Vec<_> = items(&table, "th")?
            .iter()
            .map(|th| escape(&th.text_content().unwrap_or_default()))
            .collect();
        let mut html = String::new();
        for (index, row) in leases.items().enumerate() {
            let _ = write!(html, r#"<tr class="tr cbi-rowstyle-{}">"#, 1 + index % 2);
            for (title, cell) in headers.iter().zip(cells(page, &row, hints, v6, iface)) {
                let _ = write!(
                    html,
                    r#"<td class="td" data-title="{title}"><span>{cell}</span></td>"#
                );
            }
            html.push_str("</tr>");
        }
        if html.is_empty() {
            let _ = write!(
                html,
                r#"<tr class="tr placeholder"><td class="td" colspan="{}"><em>{}</em></td></tr>"#,
                headers.len(),
                escape(&page.tr(if leases.is_list() {
                    "There are no active leases"
                } else {
                    "Request failed"
                }))
            );
        }
        for row in items(&table, "tr:not(.table-titles)")? {
            row.remove()
        }
        child(&table, "tbody")?.insert_adjacent_html("beforeend", &html)?;
    }
    sort::restore(&page.view)?;
    for headers in items(&page.view, "table[data-leases] .table-titles")? {
        sort::announce_sort(&headers)?;
    }
    Ok(())
}

pub(crate) fn attach(
    window: &Window,
    view: &Element,
    refresh: Element,
    poll: Rc<Poll>,
) -> Result<(), JsValue> {
    let page = Editor::new(view)?;
    let hints = parsed(view, "data-hints")?;
    let ledger = ledger::Ledger::attach(&page)?;
    let url = format!("{}?leases=1", window.location().pathname()?);
    let clock = poll.clone();
    let tick = move || {
        if page.view.has_attribute("data-pending") {
            return;
        }
        let current = page.clone();
        let snapshot = hints.clone();
        let list = Rc::clone(&ledger);
        let receive = move |body: Option<String>| {
            let reply = Value(
                body.and_then(|s| JSON::parse(&s).ok())
                    .unwrap_or(JsValue::NULL),
            );
            let _ = list.update(&reply.get("dhcp_leases"));
            let _ = update(&current, &snapshot, &reply);
        };
        if poll_reply(&poll, &page.view, &url, receive).is_err() {
            let missing = Value(JsValue::NULL);
            let _ = ledger.update(&missing);
            let _ = update(&page, &hints, &missing);
        }
    };
    tick();
    status::install(window, refresh, clock, 5000, tick)
}
