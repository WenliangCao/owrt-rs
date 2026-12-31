//! An authenticated request snapshot shared by the status sections.
//! The browser owns presentation and events, not privileged device I/O.

pub(crate) mod deck;
pub(crate) mod devices;
mod leases;
mod network;
mod ports;
mod traffic;
pub(crate) use ports::{zone_background, zone_style};
pub(crate) mod upgrades;
pub use leases::reserve;
pub(crate) use network::{Snapshot as Network, natural, uplink_families};

use crate::bus::{Call, string};
use crate::page::{Page, escape};
use crate::session::Session;
use owrt_ubus::json::Json;

pub fn fetch(bus: &mut impl Call, s: &Session, obj: &str, method: &str) -> Json {
    s.invoke(bus, obj, method, []).unwrap_or(Json::Null)
}

fn field<'a>(value: &'a Json, key: &str) -> &'a str {
    value.get(key).and_then(Json::as_str).unwrap_or_default()
}

fn rows<'a>(value: &'a Json, key: &str) -> &'a [Json] {
    value.get(key).and_then(Json::as_array).unwrap_or_default()
}

fn members(v: &Json) -> &[(String, Json)] {
    match v {
        Json::Object(items) => items,
        _ => &[],
    }
}

fn strings<'a>(value: &'a Json, key: &str) -> Vec<&'a str> {
    match value.get(key) {
        Some(Json::Array(v)) => v.iter().filter_map(Json::as_str).collect(),
        Some(Json::Str(s)) => s.split_ascii_whitespace().collect(),
        _ => vec![],
    }
}

fn config(bus: &mut impl Call, s: &Session, name: &str) -> Json {
    s.invoke(bus, "uci", "get", [("config", string(name))])
        .ok()
        .and_then(|j| j.get("values").cloned())
        .unwrap_or(Json::Null)
}

fn feature(features: &Json, key: &str) -> bool {
    matches!(features.get(key), Some(Json::Bool(true) | Json::Object(_)))
}

pub(crate) fn num(data: &Json, key: &str) -> Option<i64> {
    match data.get(key) {
        Some(Json::Int(n)) => Some(*n),
        _ => None,
    }
}

pub fn clock_attributes(bus: &mut impl Call, session: &Session, default_zone: &str) -> String {
    let system = config(bus, session, "system");
    let core = match &system {
        Json::Object(list) => list
            .iter()
            .find(|(_, s)| s.get(".type").and_then(Json::as_str) == Some("system"))
            .map(|(_, s)| s),
        _ => None,
    };
    time_options(core, default_zone)
}

pub fn time_options(core: Option<&Json>, default_zone: &str) -> String {
    let option = |name| core.and_then(|s| s.get(name)).and_then(Json::as_str);
    let zone = escape(&option("zonename").unwrap_or(default_zone).replace(' ', "_"));
    let style = if option("clock_timestyle").unwrap_or("0") == "0" {
        "long"
    } else {
        "full"
    };
    let hour = option("clock_hourcycle")
        .filter(|s| matches!(*s, "h11" | "h12" | "h23" | "h24"))
        .unwrap_or("");
    format!(r#"data-zone="{zone}" data-hour="{hour}" data-style="{style}""#)
}
