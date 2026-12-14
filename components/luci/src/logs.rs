//! Both log pages render static controls. Raw log data is never HTML.
mod source;
mod wrapper;
pub use wrapper::run as run_wrapper;

use crate::bus::Call;
use crate::overview;
use crate::page::{Page, escape};
use crate::session::Session;
use std::ffi::OsStr;
use std::fmt::Write as _;

pub fn is_wrapper() -> bool {
    std::env::args_os().next().as_deref() == Some(OsStr::new(source::WRAPPER))
}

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
            r#"<div id="log-loading" class="spinning">{}</div><div id="view" style="display:none"><h2>{}</h2><div id="content_syslog" class="cbi-section" data-source="{kind}" data-token="{}" {clock}>"#,
            page.t("Loading view…"),
            page.t(title),
            escape(&s.token)
        );
        let not = page.t("Not");
        match self {
            Self::System => {
                let _ = write!(
                    out,
                    r#"<div class="cbi-section-descr"></div><div style="margin-bottom:10px"><label for="invertLogFacilitySearch" style="margin-right:5px">{not}</label><input id="invertLogFacilitySearch" type="checkbox" class="cbi-input-checkbox"><label for="logFacilitySelect" style="margin: 0 5px">{}</label><select id="logFacilitySelect" class="cbi-input-select" style="margin-bottom:10px">{}</select><label for="invertLogSeveritySearch" style="margin: 0 5px">{not}</label><input id="invertLogSeveritySearch" type="checkbox" class="cbi-input-checkbox"><label for="logSeveritySelect" style="margin: 0 5px">{}</label><select id="logSeveritySelect" class="cbi-input-select">{}</select></div>"#,
                    page.t("facility:"),
                    options(page, &FACILITIES),
                    page.t("severity:"),
                    options(page, &LEVELS)
                );
            }
            Self::Kernel => {
                let _ = write!(
                    out,
                    r#"<div style="margin-bottom:10px"><label for="invertLogFacilitySearch" style="margin-right:5px">{not}</label><input id="invertLogRangeTime" type="checkbox" class="cbi-input-checkbox"><label for="logFacilitySelect" style="margin: 0 5px">{}</label><input id="logFromTime" class="cbi-input-text" style="margin-bottom:10px" type="number" min="0" step="0.1" placeholder="0.000000"><label for="logSeveritySelect" style="margin: 0 5px">{}</label><input id="logToTime" class="cbi-input-text" style="margin-bottom:10px" type="number" min="0" step="0.1" placeholder="0.000000"></div><div style="margin-bottom:10px"><label for="invertLogSeveritySearch" style="margin-right:5px">{not}</label><input id="invertSeverity" type="checkbox" class="cbi-input-checkbox">&nbsp;<select id="logSeveritySelect" class="cbi-input-select"><option value="">{}</option>"#,
                    page.t("between:"),
                    page.t("and:"),
                    page.t("Default")
                );
                for (i, (_, label)) in LEVELS.iter().enumerate().skip(1) {
                    let _ = write!(out, r#"<option value="{i}">{}</option>"#, page.t(label));
                }
                let _ = write!(
                    out,
                    r#"</select><label for="logSeveritySelect" style="margin: 0 5px">{}</label></div><div style="margin-bottom:10px"><label for="invertAscendingSort" style="margin-right:5px">{}</label><input id="invertAscendingSort" type="checkbox" class="cbi-input-checkbox"></div>"#,
                    page.t("and above"),
                    page.t("Reverse sort")
                );
            }
        }
        let _ = write!(
            out,
            r#"<div style="margin-bottom:10px"><label for="invertLogTextSearch" style="margin-right:5px">{not}</label><input id="invertLogTextSearch" type="checkbox" class="cbi-input-checkbox"><label for="logTextFilter" style="margin: 0 5px">{}</label><input id="logTextFilter" class="cbi-input-text">"#,
            page.t("including:")
        );
        if self == Self::System {
            let _ = write!(
                out,
                r#"<label for="logMaxRows" style="margin: 0 5px">{}</label><input id="logMaxRows" type="number" class="cbi-input">"#,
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
        let _ = write!(
            out,
            r#"</div><div style="padding-bottom: 20px"><button id="scrollDownButton" class="cbi-button cbi-button-neutral">{}</button></div><textarea id="syslog" style="font-size:12px" readonly="readonly" wrap="off" rows="1"></textarea><div style="padding-bottom: 20px"><button id="scrollUpButton" class="cbi-button cbi-button-neutral">{}</button></div></div></div>"#,
            escape(tail),
            escape(head)
        );
        out
    }
}
