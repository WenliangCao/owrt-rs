//! Both log pages render static controls. Raw log data is never HTML.
mod source;
mod wrapper;
pub use wrapper::run as run_wrapper;

use crate::bus::Call;
use crate::overview;
use crate::page::{Page, escape};
use crate::session::Session;
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Log {
    System,
    Kernel,
}

impl Log {
    pub fn route(path: &str) -> Option<Self> {
        match path {
            "admin/status/logs/syslog" => Some(Self::System),
            "admin/status/logs/dmesg" => Some(Self::Kernel),
            _ => None,
        }
    }
}

// The installed filter uses the same token for cron and the scheduling
// daemon, including the spelling of facility 15. Keep both visible.
const FACILITIES: [(&str, &str); 24] = [
    ("kern", "Kernel"),
    ("user", "User"),
    ("mail", "Mail"),
    ("daemon", "Daemon"),
    ("auth", "Auth"),
    ("syslog", "Syslog"),
    ("lpr", "LPR"),
    ("news", "News"),
    ("uucp", "UUCP"),
    ("cron", "Cron"),
    ("authpriv", "Auth Priv"),
    ("ftp", "FTP"),
    ("ntp", "NTP"),
    ("security", "Log audit"),
    ("console", "Log alert"),
    ("cron", "Scheduling daemon"),
    ("local0", "Local 0"),
    ("local1", "Local 1"),
    ("local2", "Local 2"),
    ("local3", "Local 3"),
    ("local4", "Local 4"),
    ("local5", "Local 5"),
    ("local6", "Local 6"),
    ("local7", "Local 7"),
];
const LEVELS: [(&str, &str); 8] = [
    ("emerg", "Emergency"),
    ("alert", "Alert"),
    ("crit", "Critical"),
    ("err", "Error"),
    ("warn", "Warning"),
    ("notice", "Notice"),
    ("info", "Info"),
    ("debug", "Debug"),
];

fn options(page: &Page<'_>, values: &[(&str, &str)]) -> String {
    let mut options = format!(r#"<option value="any" selected>{}</option>"#, page.t("Any"));
    for (key, label) in values {
        let _ = write!(
            options,
            r#"<option value="{key}">{}</option>"#,
            page.t(label)
        );
    }
    options
}

impl Log {
    pub fn view(self, page: &Page<'_>, bus: &mut impl Call, s: &Session) -> String {
        let (kind, title, clock) = match self {
            Self::System => ("ring", "System Log", overview::clock_attributes(bus, s, "")),
            Self::Kernel => ("kernel", "Kernel Log", String::new()),
        };
        let mut out = format!(
            r#"<div id="log-loading" role="status">{}</div><div id="view" style="display:none"><div id="content_syslog" data-source="{kind}" data-token="{}" data-failure="{}" {clock}>
<aside class="log-tools"><div class="log-modes"><button type="button" id="log-events" aria-pressed="true">{}<span id="log-count"></span></button><button type="button" id="log-raw" aria-pressed="false">{}</button></div>
<details id="log-filters" open><summary>{}</summary>"#,
            page.t("Loading view…"),
            escape(&s.token),
            page.label("Unable to read log", "无法读取日志"),
            page.label("Events", "全部事件"),
            page.label("Raw log", "原始日志"),
            page.label("Filters", "筛选条件")
        );
        let not = page.t("Not");
        let inverse = |id: &str| {
            format!(
                r#"<span class="log-check"><input id="{id}" type="checkbox" class="cbi-input-checkbox"><label for="{id}">{not}</label></span>"#
            )
        };
        match self {
            Self::System => {
                for (field, invert, label, entries) in [
                    (
                        "logFacilitySelect",
                        "invertLogFacilitySearch",
                        "facility:",
                        &FACILITIES[..],
                    ),
                    (
                        "logSeveritySelect",
                        "invertLogSeveritySearch",
                        "severity:",
                        &LEVELS[..],
                    ),
                ] {
                    let _ = write!(
                        out,
                        r#"<div><label for="{field}">{}</label>{}<select id="{field}" class="cbi-input-select">{}</select></div>"#,
                        page.t(label),
                        inverse(invert),
                        options(page, entries)
                    );
                }
            }
            Self::Kernel => {
                let _ = write!(
                    out,
                    r#"<div><label for="logFromTime">{}</label>{}<input id="logFromTime" class="cbi-input-text" type="number" min="0" step="0.1" placeholder="0.000000"></div>
<div><label for="logToTime">{}</label><input id="logToTime" class="cbi-input-text" type="number" min="0" step="0.1" placeholder="0.000000"></div>
<div><label for="logSeveritySelect">{} {}</label>{}<select id="logSeveritySelect" class="cbi-input-select"><option value="">{}</option>"#,
                    page.t("between:"),
                    inverse("invertLogRangeTime"),
                    page.t("and:"),
                    page.t("severity:"),
                    page.t("and above"),
                    inverse("invertSeverity"),
                    page.t("Default")
                );
                for (i, (_, label)) in LEVELS.iter().enumerate().skip(1) {
                    let _ = write!(out, r#"<option value="{i}">{}</option>"#, page.t(label));
                }
                let _ = write!(
                    out,
                    r#"</select></div><div class="log-order"><input id="invertAscendingSort" type="checkbox" class="cbi-input-checkbox"><label for="invertAscendingSort">{}</label></div>"#,
                    page.t("Reverse sort")
                );
            }
        }
        let _ = write!(
            out,
            r#"<div><label for="logTextFilter">{}</label>{}<input id="logTextFilter" class="cbi-input-text" autocomplete="off"></div>"#,
            page.t("including:"),
            inverse("invertLogTextSearch")
        );
        if self == Self::System {
            let _ = write!(
                out,
                r#"<div><label for="logMaxRows">{}</label><input id="logMaxRows" type="number" class="cbi-input"></div>"#,
                page.t("Max rows:")
            );
        }
        let tail = page.lang.context(
            "Scroll to tail",
            "scroll to bottom (the tail) of the log file",
        );
        let head = page
            .lang
            .context("Scroll to head", "scroll to top (the head) of the log file");
        let title = page.t(title);
        let index = page.label("Timeline", "时间轴");
        let _ = write!(
            out,
            r#"</details></aside>
<div id="log-index" role="group" aria-label="{index}"><strong>{index}</strong><div id="log-ticks"></div></div>
<div class="log-results"><div class="log-heading"><h2>{title}</h2><span id="log-range"></span><button id="scrollDownButton" class="cbi-button cbi-button-neutral">{}</button></div>
<div id="log-empty" class="empty-state" hidden>{}</div><div id="log-list"></div>
<textarea id="syslog" aria-label="{title}" readonly="readonly" wrap="off" rows="1" hidden></textarea>
<div class="log-foot"><div class="log-pages"><button id="log-prev" type="button">{}</button><button id="log-next" type="button">{}</button></div><button id="scrollUpButton" class="cbi-button cbi-button-neutral">{}</button></div></div></div></div>"#,
            escape(tail),
            page.label("No matching events", "没有相关事件"),
            page.label("Previous", "上一页"),
            page.label("Next", "下一页"),
            escape(head)
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bus::Rpc, config::Theme, i18n::Catalog};
    use owrt_ubus::json::Json;

    struct Offline;
    impl Call for Offline {
        fn call(&mut self, _: &str, _: &str, _: Json) -> Rpc<Json> {
            Err(owrt_ubus::status::NOT_FOUND)
        }
    }

    #[test]
    fn raw_view_and_labeled_filters_remain_available() {
        let catalog = Catalog::read("en".into());
        let session = Session {
            id: String::new(),
            token: "<fixture>".into(),
            acl: Json::Null,
        };
        for (path, count) in [
            ("admin/status/logs/dmesg", 8),
            ("admin/status/logs/syslog", 34),
        ] {
            let page = Page {
                requested_path: path,
                lang: &catalog,
                theme: Theme::Auto,
                host: "Guest",
                recovery: false,
            };
            let html = Log::route(path)
                .unwrap()
                .view(&page, &mut Offline, &session);
            assert_eq!(html.matches("<option ").count(), count);
            assert!(html.contains(r#"id="log-loading" role="status""#));
            for label in html.split("<label for=\"").skip(1) {
                let id = label.split_once('"').unwrap().0;
                assert_eq!(html.matches(&format!(r#"id="{id}""#)).count(), 1, "{id}");
            }
            for id in [
                "log-events",
                "log-raw",
                "log-list",
                "logTextFilter",
                "syslog",
                "scrollUpButton",
                "scrollDownButton",
            ] {
                assert_eq!(html.matches(&format!(r#"id="{id}""#)).count(), 1);
            }
            assert!(html.contains(r#"readonly="readonly" wrap="off""#));
            assert!(html.contains("&lt;fixture&gt;"));
        }
    }
}
