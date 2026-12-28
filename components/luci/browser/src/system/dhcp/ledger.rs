//! Join configured reservations to active IPv4 leases without a second poll.
//! The original tables retain expired entries, arbitrary host rules and IPv6.
use super::{Editor, Value, attr, child, escape, items, parsed, uptime};
use crate::{check::dhcp, listen, system::value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    rc::Rc,
};
use wasm_bindgen::JsValue;
use web_sys::Element;

// HomeLab shows ten entries before the user expands the list.
const PREVIEW: usize = 10;

type Address = (Ipv4Addr, String);
#[derive(Clone, Default)]
struct Entry {
    name: String,
    reservation: Option<String>,
    // None is a reservation without an active lease. Zero means unlimited.
    remaining: Option<i64>,
    conflict: bool,
}

impl Entry {
    fn kind(&self) -> &'static str {
        if self.conflict {
            "conflict"
        } else if self.reservation.is_some() {
            "static"
        } else {
            "dynamic"
        }
    }
}

fn reservations(view: &Element) -> Result<BTreeMap<Address, Entry>, JsValue> {
    let data = parsed(view, "data-values")?;
    let mut rows = BTreeMap::new();
    for tr in items(view, "[data-grid=host] tr[data-sid]")? {
        let host = data.get(&attr(&tr, "data-sid")?);
        let Ok(ip) = host.get("ip").raw().parse() else {
            continue;
        };
        let entry = Entry {
            name: host.get("name").raw(),
            reservation: Some(host.get("leasetime").raw()),
            ..Entry::default()
        };
        let macs = host.get("mac");
        let mut list = macs.items().peekable();
        if list.peek().is_none() {
            rows.insert((ip, String::new()), entry);
            continue;
        }
        for mac in list {
            rows.insert((ip, mac.raw().to_ascii_uppercase()), entry.clone());
        }
    }
    Ok(rows)
}

fn current(row: Value) -> Option<(Address, String, i64)> {
    let ip = row.get("ipaddr").raw().parse().ok()?;
    let mac = row.get("macaddr").raw().to_ascii_uppercase();
    let expires = row.get("expires");
    let remaining = if expires.0.as_bool() == Some(false) {
        0
    } else {
        let seconds = expires.0.as_f64()?;
        if seconds < 1. || seconds.fract() != 0. {
            return None;
        }
        seconds as i64
    };
    Some(((ip, mac), row.get("hostname").raw(), remaining))
}

fn concrete(mac: &str) -> bool {
    !mac.is_empty() && !mac.contains('*') && dhcp::invalid("host", "mac", mac).is_none()
}

fn join(
    reserved: &BTreeMap<Address, Entry>,
    live: impl Iterator<Item = (Address, String, i64)>,
) -> Vec<(Address, Entry)> {
    let mut rows = reserved.clone();
    let mut owners = BTreeSet::new();
    let mut assigned = BTreeSet::new();
    for (ip, mac) in reserved.keys() {
        if concrete(mac) {
            owners.insert(*ip);
            assigned.insert(mac.as_str());
        }
    }
    // Alternative MACs in one reservation are legal. Only a different live
    // owner or a client using a different reserved address signals a conflict.
    let mut leases = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    let mut moved = BTreeSet::new();
    for (key, name, seconds) in live {
        let (ip, mac) = &key;
        if concrete(mac) {
            let different = leases
                .insert(*ip, mac.clone())
                .is_some_and(|old| old != *mac);
            let exact = reserved.contains_key(&key);
            if different || (!exact && owners.contains(ip)) {
                conflicts.insert(*ip);
            }
            if !exact && assigned.contains(mac.as_str()) {
                moved.insert(mac.clone());
            }
        }
        let entry = rows.entry(key).or_default();
        entry.remaining = Some(seconds);
        if entry.name.is_empty() {
            entry.name = name;
        }
    }
    let mut rows: Vec<_> = rows.into_iter().collect();
    for ((ip, mac), row) in &mut rows {
        row.conflict = conflicts.contains(ip) || moved.contains(mac);
    }
    rows.sort_by_key(|(_, row)| !row.conflict);
    rows
}
pub(super) struct Ledger {
    root: Element,
    reserved: BTreeMap<Address, Entry>,
    rows: RefCell<Vec<(Address, Entry)>>,
    labels: BTreeMap<String, String>,
    page: Editor,
}

impl Ledger {
    pub(super) fn attach(page: &Editor) -> Result<Rc<Self>, JsValue> {
        let root = child(&page.view, "#lease-ledger")?;
        let filter = child(&root, "select")?;
        let more = child(&root, "button")?;
        let mut labels = BTreeMap::new();
        for option in items(&filter, "option")? {
            labels.insert(value(&option)?, option.text_content().unwrap_or_default());
        }
        let reserved = reservations(&page.view)?;
        let owner = Rc::new(Self {
            root,
            rows: RefCell::new(join(&reserved, std::iter::empty())),
            reserved,
            labels,
            page: page.clone(),
        });
        let ledger = Rc::clone(&owner);
        listen(&filter, "change", move |_| {
            let _ = ledger.render(false);
        })?;
        let ledger = Rc::clone(&owner);
        listen(&more, "click", move |_| {
            let _ = ledger.render(!ledger.root.has_attribute("data-all"));
        })?;
        owner.render(false)?;
        Ok(owner)
    }

    pub(super) fn update(&self, leases: &Value) -> Result<(), JsValue> {
        child(&self.root, "[data-collecting]")?.set_attribute("hidden", "")?;
        child(&self.root, "[data-unavailable]")?
            .toggle_attribute_with_force("hidden", leases.is_list())?;
        *self.rows.borrow_mut() = join(&self.reserved, leases.items().filter_map(current));
        self.render(self.root.has_attribute("data-all"))
    }

    fn describe(&self, node: &Element, (ip, mac): &Address, row: &Entry) -> Result<(), JsValue> {
        let kind = row.kind();
        if node.get_attribute("data-type").as_deref() != Some(kind)
            || node.get_attribute("data-host").as_deref() != Some(&row.name)
        {
            node.set_attribute("data-type", kind)?;
            node.set_attribute("data-host", &row.name)?;
            let name = if row.name.is_empty() {
                self.page.tr("Unknown")
            } else {
                row.name.clone()
            };
            let label = self.labels.get(kind).ok_or(JsValue::NULL)?;
            child(node,"summary")?.set_inner_html(&format!(r#"<span>{}</span><i aria-hidden="true"></i><strong>{}</strong><small><span>{ip}</span><span>{}</span></small>"#,escape(label),escape(&name),escape(mac)));
        }
        let mut text = String::new();
        if let Some(time) = row.reservation.as_ref().filter(|s| !s.is_empty()) {
            text = format!("{} {time} · ", self.page.tr("Lease time"));
        }
        let time = match row.remaining {
            None => "—".to_owned(),
            Some(0) => self.page.tr("unlimited"),
            Some(n) => uptime(n),
        };
        text.push_str(&format!("{} {time}", self.page.tr("Remaining time")));
        child(node, "div")?.set_text_content(Some(&text));
        Ok(())
    }

    fn render(&self, all: bool) -> Result<(), JsValue> {
        let filter = value(&child(&self.root, "select")?)?;
        let list = child(&self.root, "#ledger-entries")?;
        let more = child(&self.root, "button")?;
        let rows = self.rows.borrow();
        let mut count = 0;
        // Reuse each disclosure by address. Renewals keep focus, keyboard
        // navigation and the user's open details across the five-second poll.
        let mut existing = BTreeMap::new();
        for node in items(&list, "details")? {
            existing.insert(attr(&node, "data-address")?, node);
        }
        let doc = list.owner_document().ok_or(JsValue::NULL)?;
        let children = list.children();
        for (address, row) in rows
            .iter()
            .filter(|(_, r)| filter.is_empty() || r.kind() == filter)
        {
            count += 1;
            if !all && count > PREVIEW {
                continue;
            }
            let key = format!("{}/{}", address.0, address.1);
            let detail = if let Some(node) = existing.remove(&key) {
                node
            } else {
                let node = doc.create_element("details")?;
                node.set_attribute("data-address", &key)?;
                node.set_inner_html("<summary></summary><div></div>");
                node
            };
            self.describe(&detail, address, row)?;
            let position = children.item(count as u32 - 1);
            if position.as_ref() != Some(&detail) {
                list.insert_before(&detail, position.as_ref().map(AsRef::as_ref))?;
            }
        }
        for stale in existing.into_values() {
            stale.remove();
        }
        let pending = self
            .root
            .query_selector("[role=status]:not([hidden])")?
            .is_some();
        child(&self.root, "[data-empty]")?
            .toggle_attribute_with_force("hidden", count > 0 || pending)?;
        child(&more, "b")?.set_text_content(Some(&count.to_string()));
        more.toggle_attribute_with_force("hidden", count <= PREVIEW)?;
        let expanded = all && count > PREVIEW;
        self.root
            .toggle_attribute_with_force("data-all", expanded)?;
        more.set_attribute("aria-expanded", if expanded { "true" } else { "false" })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn key(octet: u8, mac: u8) -> Address {
        (
            Ipv4Addr::new(192, 0, 2, octet),
            format!("02:00:00:00:00:{mac:02X}"),
        )
    }
    fn fixed(keys: &[(u8, u8)]) -> BTreeMap<Address, Entry> {
        keys.iter()
            .map(|&(ip, mac)| {
                (
                    key(ip, mac),
                    Entry {
                        reservation: Some("12h".to_owned()),
                        ..Entry::default()
                    },
                )
            })
            .collect()
    }
    fn live(ip: u8, mac: u8) -> (Address, String, i64) {
        (key(ip, mac), "workstation".into(), 0)
    }
    #[test]
    fn renewals_keep_the_reservation_and_alternative_adapters_are_valid() {
        let reserved = fixed(&[(31, 10), (31, 11)]);
        let rows = join(&reserved, [live(31, 11), live(4, 1)].into_iter());
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].1.kind(), "dynamic");
        assert_eq!(rows[1].1.remaining, None);
        assert_eq!(rows[2].1.kind(), "static");
        assert_eq!(rows[2].1.name, "workstation");
        assert_eq!(rows[2].1.remaining, Some(0));
    }
    #[test]
    fn show_both_sides_of_a_conflict_then_clear_it_after_expiration() {
        let reserved = fixed(&[(31, 1), (32, 2), (42, 4)]);
        let rows = join(
            &reserved,
            [live(32, 9), live(45, 4), live(30, 10)].into_iter(),
        );
        assert_eq!(
            rows.iter()
                .map(|((ip, _), r)| (ip.octets()[3], r.kind()))
                .collect::<Vec<_>>(),
            [
                (32, "conflict"),
                (32, "conflict"),
                (42, "conflict"),
                (45, "conflict"),
                (30, "dynamic"),
                (31, "static")
            ]
        );
        assert!(
            join(&reserved, std::iter::empty())
                .iter()
                .all(|(_, row)| row.kind() == "static")
        );
        let rows = join(&BTreeMap::new(), [live(31, 1), live(31, 2)].into_iter());
        assert!(rows.iter().all(|(_, row)| row.conflict));
    }
}
