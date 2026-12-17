//! The Bootstrap table and textarea remain ordinary HTML. User-supplied
//! service names and file contents never become markup.
use super::{Editor, units};
use crate::{
    page::{Page, escape},
    session::Session,
};
use owrt_ubus::json::Json;
use std::fmt::Write as _;

const WARNING: &str = "You can enable or disable installed init scripts here. Changes will be applied after a device reboot.<br /><strong>Warning: If you disable essential init scripts like \"network\", your device might become inaccessible!</strong>";
const LOCAL: &str = "This is the content of /etc/rc.local. Insert your own commands here (in front of 'exit 0') to execute them at the end of the boot process.";

fn button(out: &mut String, disabled: &str, action: &str, class: &str, label: &str) {
    let _ = write!(
        out,
        r#"<button class="btn cbi-button-{class}" data-action="{action}"{disabled}>{label}</button>"#
    );
}

fn table(out: &mut String, page: &Page<'_>, list: &Json, disabled: &str) {
    let priority = page.t("Start priority");
    let init = page.t("Initscript");
    let warning = page
        .t(WARNING)
        .replace("&lt;br /&gt;", "<br>")
        .replace("&lt;strong&gt;", "<strong>")
        .replace("&lt;/strong&gt;", "</strong>");
    let _ = write!(
        out,
        r#"<p>{warning}</p><table class="table" data-sort-key="startup"><tr class="tr table-titles"><th class="th" data-sortable-row="true">{priority}</th><th class="th" data-sortable-row="true">{init}</th><th class="th nowrap cbi-section-actions"></th></tr>"#
    );
    let enabled = page.t("Enabled");
    let off = page.t("Disabled");
    let actions = [
        ("start", "Start"),
        ("restart", "Restart"),
        ("reload", "Reload"),
        ("stop", "Stop"),
    ]
    .map(|(action, label)| {
        let context = format!("daemon {action} action");
        (action, escape(page.lang.context(label, &context)))
    });
    for (index, unit) in units::list(list).into_iter().enumerate() {
        let name = escape(unit.name);
        let _ = write!(
            out,
            r#"<tr class="tr cbi-rowstyle-{}" data-unit="{name}"><td class="td" data-title="{priority}">{:02}</td><td class="td" data-title="{init}">{name}</td><td class="td nowrap cbi-section-actions"><div>"#,
            index % 2 + 1,
            unit.priority
        );
        if unit.enabled {
            button(out, disabled, "disable", "positive", &enabled);
        } else {
            button(out, disabled, "enable", "negative", &off);
        }
        for (action, label) in &actions {
            button(out, disabled, action, "action", label);
        }
        out.push_str("</div></td></tr>");
    }
    out.push_str("</table>");
}

pub(super) fn view(
    page: &Page<'_>,
    editor: Editor,
    session: &Session,
    text: Option<&str>,
    list: Option<&Json>,
    writable: bool,
) -> String {
    let disabled = if writable { "" } else { " disabled" };
    let revision = editor.revision(text);
    let mut out = format!(
        r#"<div id="view" data-services data-revision="{revision}" data-token="{}""#,
        escape(&session.token)
    );
    if let Some((unit, action)) = editor.effect() {
        let _ = write!(out, r#" data-service="{unit}" data-effect="{action}""#);
    }
    for (key, message) in [
        ("dismiss", "Dismiss"),
        ("saved", "Contents have been saved."),
        ("error", "Unable to save contents: %s"),
        (
            "action-error",
            "Failed to execute \"/etc/init.d/%s %s\" action: %s",
        ),
        ("command", "Command failed"),
        ("denied", "Permission denied"),
        ("timeout", "Request timeout"),
        ("enabled", "Enabled"),
        ("disabled", "Disabled"),
    ] {
        let _ = write!(out, r#" data-{key}="{}""#, page.t(message));
    }
    out.push('>');
    let (rows, class) = if let Some(units) = list {
        let init = page.t("Initscripts");
        let local = page.t("Local Startup");
        let _ = write!(
            out,
            r##"<div><h2>{}</h2><ul class="cbi-tabmenu"><li class="cbi-tab" data-tab="init"><a href="#">{init}</a></li><li class="cbi-tab-disabled" data-tab="rc"><a href="#">{local}</a></li></ul><div data-initialized="true"><div class="cbi-section" data-tab="init" data-tab-title="{init}" data-tab-active="true">"##,
            page.t("Startup")
        );
        table(&mut out, page, units, disabled);
        let _ = write!(
            out,
            r#"</div><div class="cbi-section" data-tab="rc" data-tab-title="{local}"><p>{}</p>"#,
            page.t(LOCAL)
        );
        (20, "btn")
    } else if editor == Editor::Firewall {
        let _ = write!(
            out,
            r#"<h2>{}</h2><p>{}</p>"#,
            page.t("Firewall - Custom Rules"),
            page.t("Custom rules allow you to execute arbitrary iptables commands which are not otherwise covered by the firewall framework. The commands are executed after each firewall restart, right after the default ruleset has been loaded.")
        );
        (25, "cbi-button")
    } else {
        let _ = write!(
            out,
            r#"<h2>{}</h2><p class="cbi-section-descr">{}</p>"#,
            page.t("Scheduled Tasks"),
            page.t("This is the system crontab in which scheduled tasks can be defined.")
        );
        (25, "cbi-button")
    };
    // Custom Rules leaves its text selectable/editable even in a read-only
    // session; Save and the server-side action remain permission gated.
    let locked = if editor == Editor::Firewall {
        ""
    } else {
        disabled
    };
    // HTML strips the first LF in a textarea; preserve a file starting in LF.
    let _ = write!(
        out,
        r#"<p><textarea style="width: 100%;" rows="{rows}"{locked}>
{}</textarea></p><div class="cbi-page-actions"><button class="{class} cbi-button-save" data-action="save"{disabled}>{}</button></div>"#,
        escape(text.unwrap_or("")),
        page.t("Save")
    );
    if list.is_some() {
        out.push_str("</div></div></div>");
    }
    out.push_str("</div>");
    out
}
