//! The stock include is conditional on a typed modem in getBoardJSON.
//! A menu entry or a successful but empty metrics response is not a line.
use super::{Call, Json, Page, Session, escape, fetch, field, item, num, section, uptime};
use std::fmt::Write as _;

fn rate(n: f64) -> String {
    let mut n = n;
    let mut suffix = "";
    for prefix in ["K", "M", "G", "T", "P", "E"] {
        if n <= 1000. {
            break;
        }
        n /= 1000.;
        suffix = prefix;
    }
    if suffix.is_empty() {
        format!("{n} b/s")
    } else {
        format!("{n:.3} {suffix}b/s")
    }
}

fn pair(dsl: &Json, key: &str, format: impl Fn(f64) -> String) -> String {
    let side = |direction| {
        let n = match dsl.get(direction).and_then(|d| d.get(key)) {
            Some(Json::Int(n)) => *n as f64,
            Some(Json::Float(n)) if n.is_finite() => *n,
            _ => return "-".to_owned(),
        };
        format(n)
    };
    format!("{} / {}", side("downstream"), side("upstream"))
}

pub(super) fn append(p: &Page, out: &mut String, bus: &mut impl Call, s: &Session) {
    let board = fetch(bus, s, "luci-rpc", "getBoardJSON");
    if !board
        .get("dsl")
        .and_then(|dsl| dsl.get("modem"))
        .is_some_and(|v| !field(v, "type").is_empty())
    {
        return;
    }
    let line = fetch(bus, s, "dsl", "metrics");
    let state = field(&line, "state");
    if state.is_empty() {
        return;
    }
    let active = if matches!(line.get("up"), Some(Json::Bool(true) | Json::Int(1))) {
        "active"
    } else {
        ""
    };
    let mut body = String::new();
    let _ = write!(
        body,
        r#"<div id="dsl_status_table" class="network-status-table"><div class="ifacebox"><div class="ifacebox-head center {active}"><strong>{}</strong></div><div class="ifacebox-body left"><span>"#,
        p.t("DSL Status")
    );
    item(&mut body, &p.t("Line State"), &escape(state));
    body += "<br>";
    let mode = field(&line, "mode");
    item(
        &mut body,
        &p.t("Line Mode"),
        &escape(if mode.is_empty() { "-" } else { mode }),
    );
    body += "<br>";
    item(
        &mut body,
        &p.t("Line Uptime"),
        &uptime(num(&line, "uptime").unwrap_or(0)),
    );
    body += "</span><span>";
    item(
        &mut body,
        &p.t("Data Rate"),
        &pair(&line, "data_rate", rate),
    );
    body += "<br>";
    item(
        &mut body,
        &p.t("Noise Margin"),
        &pair(&line, "snr", |v| format!("{v:.1} dB")),
    );
    body += "</span></div></div></div>";
    section(p, out, "DSL", &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_metric_boundary_and_missing_direction() {
        assert_eq!(rate(1000.), "1000 b/s");
        assert_eq!(rate(1_000_000.), "1000.000 Kb/s");
        assert_eq!(rate(78_900_000.), "78.900 Mb/s");
        let sample =
            owrt_ubus::json::parse(r#"{"upstream":{"data_rate":0},"downstream":{"snr":6.3}}"#)
                .unwrap();
        assert_eq!(pair(&sample, "data_rate", rate), "- / 0 b/s");
        assert_eq!(pair(&sample, "snr", |v| format!("{v:.1} dB")), "6.3 dB / -");
    }
}
