//! The displayed list is a snapshot, not a grant. Every action goes
//! through the user's file.exec authority; the CGI never signals a PID.
use crate::bus::{Call, string};
use crate::cgi::{Request, Status};
use crate::page::{Page, escape};
use crate::session::Session;
use owrt_ubus::json::Json;
use std::fmt::Write as _;
use std::num::NonZeroU32;

const COLUMNS: [(&str, &str); 5] = [
    ("PID", "PID"),
    ("USER", "Owner"),
    ("COMMAND", "Command"),
    ("%CPU", "CPU usage (%)"),
    ("%MEM", "Memory usage (%)"),
];

#[derive(Clone, Copy)]
enum Signal {
    HangUp = 1,
    Terminate = 15,
    Kill = 9,
}

impl Signal {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "1" => Some(Self::HangUp),
            "15" => Some(Self::Terminate),
            "9" => Some(Self::Kill),
            _ => None,
        }
    }

    fn button(self, page: &Page<'_>, html: &mut String) {
        let (class, text) = match self {
            Self::HangUp => ("action", "Hang Up"),
            Self::Terminate => ("negative", "Terminate"),
            Self::Kill => ("negative", "Kill"),
        };
        let _ = write!(
            html,
            r#"<button class="btn cbi-button-{class}" data-signal="{}">{}</button>"#,
            self as u8,
            page.t(text)
        );
    }
}

fn pid(value: &str) -> Option<NonZeroU32> {
    // Never accept process-group semantics, signs or extra option text.
    let n = value.parse::<NonZeroU32>().ok()?;
    (n.get() <= i32::MAX as u32 && value.bytes().all(|b| b.is_ascii_digit())).then_some(n)
}

pub fn signal(
    bus: &mut impl Call,
    session: &Session,
    req: &Request,
    writable: bool,
) -> Result<(), Status> {
    if !writable || req.posted("token") != Some(&session.token) {
        return Err(Status::Forbidden);
    }
    let process = req.posted("pid").and_then(pid).ok_or(Status::Bad)?;
    let action = req
        .posted("signal")
        .and_then(Signal::parse)
        .ok_or(Status::Bad)?;
    let params = Json::Array(vec![
        string(format!("-{}", action as u8)),
        string(process.to_string()),
    ]);
    // The snapshot can outlive its PID. Never retry a failed or lost signal.
    let reply = session
        .invoke(
            bus,
            "file",
            "exec",
            [("command", string("/bin/kill")), ("params", params)],
        )
        .map_err(Status::Ubus)?;
    if crate::bus::command_succeeded(&reply) {
        Ok(())
    } else {
        Err(Status::Unavailable)
    }
}

pub fn snapshot(bus: &mut impl Call, session: &Session) -> Result<Json, Status> {
    let reply = session
        .invoke(bus, "luci", "getProcessList", [])
        .map_err(Status::Ubus)?;
    let items = reply
        .get("result")
        .and_then(Json::as_array)
        .ok_or(Status::Unavailable)?;
    Ok(project(items))
}

fn project(items: &[Json]) -> Json {
    let mut rows: Vec<_> = items
        .iter()
        .filter_map(|row| Some((pid(row.get("PID")?.as_str()?)?, row)))
        .collect();
    rows.sort_by_key(|&(pid, _)| pid);
    Json::Array(
        rows.into_iter()
            .map(|(_, row)| {
                Json::Array(
                    COLUMNS
                        .iter()
                        .map(|(field, _)| {
                            string(row.get(field).and_then(Json::as_str).unwrap_or_default())
                        })
                        .collect(),
                )
            })
            .collect(),
    )
}

pub fn view(page: &Page<'_>, bus: &mut impl Call, session: &Session) -> Result<String, Status> {
    let rows = snapshot(bus, session)?;
    Ok(render(page, &session.token, &rows))
}

fn render(page: &Page<'_>, token: &str, rows: &Json) -> String {
    let mut html = format!(
        r#"<div id="view" data-process-token="{}" data-denied="{}" data-error="{}" data-timeout="{}" data-dismiss="{}"><h2>{}</h2><div class="cbi-map-descr">{}</div><div class="process-tools"><input type="search" id="process-filter" class="table-filter" aria-label="{filter}" placeholder="{filter}" autocomplete="off" spellcheck="false" aria-controls="processes"><output for="process-filter" id="process-count"></output></div><div class="cbi-section view-card"><table class="table" id="processes"><tr class="tr table-titles">"#,
        escape(token),
        page.t("Permission denied"),
        page.label(
            "Could not confirm the signal. Refresh the process list.",
            "无法确认信号已送达，请刷新进程列表。"
        ),
        page.t("Timeout"),
        page.t("Dismiss"),
        page.t("Processes"),
        page.t(
            "This list gives an overview over currently running system processes and their status."
        ),
        filter = page.label("Search PID, owner or command", "搜索 PID、用户名或命令")
    );
    let headers = COLUMNS.map(|(_, title)| page.t(title));
    for title in &headers {
        let _ = write!(
            html,
            r#"<th class="th" scope="col"><button type="button" disabled>{title}</button></th>"#
        );
    }
    let _ = write!(
        html,
        r#"<th class="th center nowrap cbi-section-actions" scope="col">{}</th></tr></table><p id="process-none" class="empty-state" role="status" hidden>{}</p></div>"#,
        page.label("Actions", "操作"),
        page.label("No matching processes", "没有匹配的进程")
    );
    let _ = write!(
        html,
        r#"<template id="process-empty"><tr class="tr placeholder"><td class="td" colspan="6"><em>{}</em></td></tr></template>"#,
        page.t("No information available")
    );
    html.push_str(r#"<template id="process-row"><tr class="tr">"#);
    for ((field, _), title) in COLUMNS.iter().zip(headers) {
        let _ = write!(html, r#"<td class="td" data-title="{title}">"#);
        if *field == "COMMAND" {
            html.push_str(r#"<span style="word-break: break-word"></span>"#);
        }
        html.push_str("</td>");
    }
    html.push_str(r#"<td class="td center nowrap cbi-section-actions"><div>"#);
    Signal::HangUp.button(page, &mut html);
    html.push(' ');
    Signal::Terminate.button(page, &mut html);
    html.push(' ');
    Signal::Kill.button(page, &mut html);
    html.push_str("</div></td></tr></template>");
    // A literal '<' can terminate a script element even with a data MIME
    // type. Encode it as JSON and populate cells using textContent only.
    let data = rows.to_compact().replace('<', r"\u003c");
    let _ = write!(
        html,
        r#"<script type="application/json" id="process-data">{data}</script></div>"#
    );
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bus::object, config::Theme, i18n::Catalog};

    #[test]
    fn only_individual_pids_and_three_actions() {
        for invalid in ["0", "-1", "+1", " 1", "1 2", "1,2", "2147483648", ""] {
            assert_eq!(pid(invalid), None);
        }
        assert_eq!(pid("2147483647").unwrap().get(), i32::MAX as u32);
        for n in 0..=255 {
            assert_eq!(
                Signal::parse(&n.to_string()).is_some(),
                matches!(n, 1 | 9 | 15)
            );
        }
        assert!(Signal::parse("01").is_none());
    }

    #[test]
    fn commands_are_text_and_the_initial_order_is_numeric() {
        let lang = Catalog::read("en".into());
        let page = Page {
            requested_path: "admin/status/processes",
            lang: &lang,
            theme: Theme::Auto,
            host: "Atlas",
            recovery: false,
        };
        let row = |id: &str| {
            object([
                ("PID", string(id)),
                ("COMMAND", string("a </script><b>word</b> &")),
            ])
        };
        let rows = project(&[row("11"), row("0"), row("8")]);
        let html = render(&page, "abc", &rows);
        assert_eq!(html.matches("</script>").count(), 1);
        assert!(!html.contains("<b>"));
        assert_eq!(html.matches("data-signal=").count(), 3);
        assert_eq!(
            html.matches(r#"<button type="button" disabled>"#).count(),
            COLUMNS.len()
        );
        assert!(html.contains(r#"aria-controls="processes""#));
        assert!(html.contains("No matching processes"));
        let json = html
            .split_once("id=\"process-data\">")
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        assert_eq!(owrt_ubus::json::parse(json).unwrap(), rows);
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].as_array().unwrap()[0].as_str(), Some("8"));
    }
}
