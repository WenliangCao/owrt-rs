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

fn schedule(out: &mut String, page: &Page<'_>, disabled: &str) {
    let label = |en: &'static str, zh: &'static str| page.label(en, zh);
    let add = label("New", "新增");
    let close = label("Collapse", "收起");
    let reload = label("Refresh scheduled tasks", "刷新计划任务");
    let _ = write!(
        out,
        r#"<section class="gw-panel" id="schedule" hidden
        data-unit-label="{}" data-empty="{}" data-off="{}" data-on="{}" data-delete="{}"
        data-confirm-off="{}" data-confirm-on="{}" data-confirm-delete="{}"
        data-invalid="{}" data-dirty="{}" data-refresh-confirm="{}" data-unlisted="{}" data-rejected="{}">
        <div class="gw-head"><div><h3>{}</h3><span id="cron-count"></span></div>
        <div><button type="button" data-job="open" aria-expanded="false" aria-controls="cron-form" data-add="{add}" data-close="{close}"{disabled}><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2 6h8M6 2v8"/></svg><span>{add}</span></button>
        <button type="button" class="gw-icon" data-job="refresh" aria-label="{reload}" title="{reload}"><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M10 4a4.4 4.4 0 1 0 .1 4M10 1.3V4H7.3"/></svg></button></div></div>
        <fieldset class="gw-form" id="cron-form" hidden{disabled}><div class="gw-presets">"#,
        label("tasks", "项"),
        label("No scheduled tasks", "暂无计划任务"),
        label("Disable", "停用"),
        label("Enable", "启用"),
        label("Delete", "删除"),
        label("Confirm disable", "确认停用"),
        label("Confirm enable", "确认启用"),
        label("Confirm delete", "确认删除"),
        label(
            "Use five numeric cron fields or edit the file below.",
            "请填写五段数字格式的 Cron 表达式，其他格式请使用原文编辑。"
        ),
        label(
            "Save or undo your changes to the file first.",
            "原文有未保存的修改，请先保存或撤销修改。"
        ),
        label("Discard edits and refresh", "放弃编辑并刷新"),
        label(
            "Some entries are shown only in the file editor.",
            "部分条目仅在原文中显示。"
        ),
        label(
            "The file may have changed or the request was invalid. Check your draft before refreshing.",
            "文件可能已变更，或提交内容无效。刷新前请核对并保留草稿。"
        ),
        page.t("Scheduled Tasks")
    );
    for (expr, en, zh) in [
        ("*/5 * * * *", "Every 5 minutes", "每 5 分钟"),
        ("0 * * * *", "Hourly", "每小时"),
        ("0 3 * * *", "Daily 03:00", "每日 03:00"),
        ("0 4 * * 0", "Sunday 04:00", "每周日 04:00"),
    ] {
        let _ = write!(
            out,
            r#"<button type="button" data-job="preset" value="{expr}">{}</button>"#,
            label(en, zh)
        );
    }
    let _ = write!(
        out,
        r#"</div><div class="gw-fields">
        <label>{}<input id="cron-time" value="0 3 * * *" placeholder="0 3 * * *" spellcheck="false" autocomplete="off"></label>
        <label>{}<input id="cron-command" placeholder="/etc/init.d/..." spellcheck="false" autocomplete="off"></label>
        <label>{}<input id="cron-note" placeholder="{}" autocomplete="off"></label></div>
        <div class="gw-submit"><button type="button" data-job="create" class="gw-primary" data-confirm="{}" disabled><span>{}</span></button></div></fieldset>
        <div id="cron-status" role="status" hidden></div><div id="cron-rows"></div></section>
        <details id="cron-raw" class="gw-panel" open><summary id="cron-editor-label">{}</summary>
        <p>{} {}</p>"#,
        label("Cron expression", "Cron 表达式"),
        label("Command", "执行命令"),
        label("Note (optional)", "备注（可选）"),
        label("Brief description", "简短描述用途"),
        label("Confirm adding task", "确认写入定时任务"),
        label("Add task", "添加任务"),
        label("Edit crontab", "编辑原文"),
        page.t("This is the system crontab in which scheduled tasks can be defined."),
        label(
            "Only numeric schedules appear above. Other entries and comments are preserved here.",
            "上方列表仅显示数字格式的计划任务，其他条目和注释保留在这里。"
        )
    );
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
        let _ = write!(
            out,
            r#" data-service="{unit}" data-effect="{action}" data-partial="{}""#,
            page.label(
                "File written, but the service action failed. Check the service before retrying.",
                "文件已写入，但服务操作失败。请检查服务状态后再试。"
            )
        );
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
            r##"<div class="cbi-map record-list"><h2>{}</h2><ul class="cbi-tabmenu"><li class="cbi-tab" data-tab="init"><a href="#">{init}</a></li><li class="cbi-tab-disabled" data-tab="rc"><a href="#">{local}</a></li></ul><div data-initialized="true"><div class="cbi-section" data-tab="init" data-tab-title="{init}" data-tab-active="true">"##,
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
        schedule(&mut out, page, disabled);
        (25, "cbi-button")
    };
    // Custom Rules leaves its text selectable/editable even in a read-only
    // session; Save and the server-side action remain permission gated.
    let locked = if editor == Editor::Firewall {
        ""
    } else {
        disabled
    };
    let label = if editor == Editor::Schedule {
        r#" aria-labelledby="cron-editor-label""#
    } else {
        ""
    };
    // HTML strips the first LF in a textarea; preserve a file starting in LF.
    let _ = write!(
        out,
        r#"<p><textarea style="width: 100%;" rows="{rows}"{locked}{label}>
{}</textarea></p><div class="cbi-page-actions"><button class="{class} cbi-button-save" data-action="save"{disabled}>{}</button></div>"#,
        escape(text.unwrap_or("")),
        page.t("Save")
    );
    if list.is_some() {
        out.push_str("</div></div></div>");
    } else if editor == Editor::Schedule {
        out.push_str("</details>");
    }
    out.push_str("</div>");
    out
}
