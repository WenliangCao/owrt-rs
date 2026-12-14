//! Shared request snapshot for the System, Memory and Storage panels.
//! Read each ubus source once. Leave locale-sensitive date formatting to
//! the browser, which knows the viewer's locale rather than the router's.

use crate::bus::{Call, object, string};
use crate::page::{Page, escape};
use crate::session::Session;
use owrt_ubus::json::Json;
use std::fmt::Write as _;

pub fn fetch(bus: &mut impl Call, s: &Session, obj: &str, method: &str) -> Json {
    if !s.permits(bus, obj, method) {
        return Json::Null;
    }
    bus.call(obj, method, object([("ubus_rpc_session", string(&s.id))]))
        .unwrap_or(Json::Null)
}

fn num(data: &Json, key: &str) -> Option<i64> {
    match data.get(key) {
        Some(Json::Int(n)) => Some(*n),
        _ => None,
    }
}

fn value(data: &Json, key: &str) -> String {
    escape(data.get(key).and_then(Json::as_str).unwrap_or("?"))
}

fn uptime(n: i64) -> String {
    let days = if n >= 86400 {
        format!("{}d ", n / 86400)
    } else {
        String::new()
    };
    format!("{days}{}h {}m {}s", (n / 3600) % 24, (n / 60) % 60, n % 60)
}

fn size(n: i64) -> String {
    let mut value = n as f64;
    let mut unit = "";
    for suffix in ["Ki", "Mi", "Gi", "Ti", "Pi", "Ei"] {
        if value <= 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = suffix;
    }
    if unit.is_empty() {
        format!("{n} B")
    } else {
        format!("{value:.2} {unit}B")
    }
}

fn progress(used: Option<i64>, total: Option<i64>) -> String {
    let (Some(used), Some(total)) = (used, total.filter(|n| *n > 0)) else {
        return "?".to_owned();
    };
    let percent = (100.0 / total as f64 * used as f64).floor() as i64;
    format!(
        r#"<div class="cbi-progressbar" title="{} / {} ({percent}%)"><div style="width:{percent}.00%"></div></div>"#,
        size(used),
        size(total)
    )
}

fn panel(page: &Page<'_>, out: &mut String, title: &str, rows: &[(&str, String)]) {
    let title = page.t(title);
    let hide = page.t("Hide");
    let show = page.t("Show");
    let _ = write!(
        out,
        r#"<div class="cbi-section fade-in" data-section="{title}"><div class="cbi-title"><h3 style="display: flex; justify-content: space-between">{title}<span class="label" style="display: flex; align-items: center; justify-content: center; min-width: 4em" data-style="inactive" data-indicator="poll-status" data-clickable="true" data-hide="{hide}" data-show="{show}">{hide}</span></h3></div><div><table class="table">"#
    );
    for (name, html) in rows {
        let _ = write!(
            out,
            r#"<tr class="tr"><td class="td left" width="33%">{}</td><td class="td left">{html}</td></tr>"#,
            page.t(name)
        );
    }
    out.push_str("</table></div></div>");
}

pub fn render(page: &Page<'_>, bus: &mut impl Call, session: &Session, board: &Json) -> String {
    let mut out = format!(
        r#"<h2 name="content">{}</h2><div id="view">"#,
        page.t("Status")
    );
    let info = fetch(bus, session, "system", "info");
    let version = fetch(bus, session, "luci", "getVersion");
    let clock = fetch(bus, session, "luci", "getUnixtime");
    let board = if session.permits(bus, "system", "board") {
        board
    } else {
        &Json::Null
    };
    let release = board.get("release").unwrap_or(&Json::Null);
    let system = if session.permits(bus, "uci", "get") {
        bus.call(
            "uci",
            "get",
            object([
                ("ubus_rpc_session", string(&session.id)),
                ("config", string("system")),
                ("type", string("system")),
            ]),
        )
        .unwrap_or(Json::Null)
    } else {
        Json::Null
    };
    let core = match system.get("values") {
        Some(Json::Object(list)) => list
            .iter()
            .find(|(_, s)| s.get(".type").and_then(Json::as_str) == Some("system"))
            .map(|(_, s)| s),
        _ => None,
    };
    let option = |name| core.and_then(|s| s.get(name)).and_then(Json::as_str);
    let zone = escape(&option("zonename").unwrap_or("UTC").replace(' ', "_"));
    let style = if option("clock_timestyle").unwrap_or("0") == "0" {
        "long"
    } else {
        "full"
    };
    let hour = option("clock_hourcycle")
        .filter(|s| matches!(*s, "h11" | "h12" | "h23" | "h24"))
        .unwrap_or("");
    let time = num(&clock, "result").map_or_else(
        || "?".to_owned(),
        |time| format!(r#"<time data-clock="{time}" data-zone="{zone}" data-hour="{hour}" data-style="{style}">?</time>"#),
    );
    let up = num(&info, "uptime")
        .filter(|u| *u > 0)
        .map_or_else(|| "?".to_owned(), uptime);
    let load = info
        .get("load")
        .and_then(Json::as_array)
        .filter(|a| a.len() >= 3)
        .map_or_else(
            || "?".into(),
            |a| {
                a[..3]
                    .iter()
                    .map(|n| match n {
                        Json::Int(v) => format!("{:.2}", *v as f64 / 65535.0),
                        _ => "?".into(),
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            },
        );
    let firmware = format!(
        "{} / {} {}",
        value(release, "description"),
        value(&version, "branch"),
        value(&version, "revision")
    );
    panel(
        page,
        &mut out,
        "System",
        &[
            ("Hostname", value(board, "hostname")),
            ("Model", value(board, "model")),
            ("Architecture", value(board, "system")),
            ("Target Platform", value(release, "target")),
            ("Firmware Version", firmware),
            ("Kernel Version", value(board, "kernel")),
            ("Local Time", time),
            ("Uptime", up),
            ("Load Average", load),
        ],
    );
    let memory = info.get("memory").unwrap_or(&Json::Null);
    let swap = info.get("swap").unwrap_or(&Json::Null);
    let total = num(memory, "total");
    let free = num(memory, "free");
    let available = num(memory, "available")
        .filter(|n| *n > 0)
        .or_else(|| free?.checked_add(num(memory, "buffered")?));
    let used = total
        .zip(free)
        .and_then(|(total, free)| total.checked_sub(free));
    let mut rows = vec![
        ("Total Available", progress(available, total)),
        ("Used", progress(used, total)),
    ];
    for (k, name) in [("buffered", "Buffered"), ("cached", "Cached")] {
        if let Some(value) = num(memory, k).filter(|n| *n > 0) {
            rows.push((name, progress(Some(value), total)));
        }
    }
    if num(swap, "total").is_some_and(|v| v > 0) {
        rows.push(("Swap free", progress(num(swap, "free"), num(swap, "total"))));
    }
    panel(page, &mut out, "Memory", &rows);
    let storage = |key: &str| {
        let stats = info.get(key).unwrap_or(&Json::Null);
        let bytes = |name| num(stats, name).and_then(|n| n.checked_mul(1024));
        progress(bytes("used"), bytes("total"))
    };
    panel(
        page,
        &mut out,
        "Storage",
        &[
            ("Disk space", storage("root")),
            ("Temp space", storage("tmp")),
        ],
    );
    out.push_str("</div>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_power_units_and_day_boundary() {
        assert_eq!(size(1024), "1024 B");
        assert_eq!(size(1024 * 1024), "1024.00 KiB");
        assert_eq!(uptime(86400), "1d 0h 0m 0s");
        assert_eq!(uptime(86399), "23h 59m 59s");
    }
}
