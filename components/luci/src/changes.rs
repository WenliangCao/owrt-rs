//! Render rpcd's session-local journal. The displayed UCI commands are text,
//! not a script: neither a shell nor HTML interprets the user's field values.

use crate::bus::Call;
use crate::config::Settings;
use crate::page::{Page, escape};
use crate::session::Session;
use owrt_ubus::json::Json;
use std::fmt::Write as _;

#[derive(Default)]
pub struct Review {
    pub indicator: String,
    pub dialog: String,
}

fn line(package: &str, edit: &[Json], added: Option<(&str, &str)>) -> Option<String> {
    let op = edit.first()?.as_str()?;
    let id = edit.get(1)?.as_str()?;
    let section = match added {
        Some((latest, ty)) if latest == id => format!("@{}[-1]", escape(ty)),
        _ => escape(id),
    };
    let key = match edit.get(2) {
        Some(Json::Int(i)) => i.to_string(),
        Some(Json::Str(s)) => escape(s),
        _ => String::new(),
    };
    let pair = format!("{package}.{section}");
    let value = || {
        Some(format!(
            "<strong>'{}'</strong>",
            escape(&edit.get(3)?.as_str()?.replace('\'', "'\"'\"'"))
        ))
    };
    Some(match (op, edit.len()) {
        ("add", 3) => format!("<ins>uci add {package} <strong>{key}</strong> # ={section}</ins>"),
        ("set", 3) => format!("<ins>uci set {package}.<strong>{section}</strong>={key}</ins>"),
        ("remove", 2) => format!("<del>uci del {package}.<strong>{section}</strong></del>"),
        ("remove", 3) => format!("<var><del>uci del {pair}.<strong>{key}</strong></del></var>"),
        ("order", 3) => format!("<var>uci reorder {pair}=<strong>{key}</strong></var>"),
        ("rename", 3) => format!("<var>uci rename {pair}=<strong>{key}</strong></var>"),
        ("set", 4) => format!("<var><ins>uci set {pair}.{key}={}</ins></var>", value()?),
        ("list-add", 4) => format!(
            "<var><ins>uci add_list {pair}.{key}={}</ins></var>",
            value()?
        ),
        ("list-del", 4) => format!(
            "<var><del>uci del_list {pair}.{key}={}</del></var>",
            value()?
        ),
        ("rename", 4) => format!("<var>uci rename {pair}.{key}={}</var>", value()?),
        _ => return None,
    })
}

fn affected(package: &str, edit: &[Json]) -> bool {
    if package != "network" || edit.first().and_then(Json::as_str) != Some("set") {
        return false;
    }
    match edit.get(2).and_then(Json::as_str) {
        Some("ipaddr" | "netmask" | "proto") => true,
        Some("disabled") => edit.get(3).and_then(Json::as_str) == Some("1"),
        _ => false,
    }
}

impl Review {
    pub fn read(page: &Page<'_>, bus: &mut impl Call, s: &Session, cfg: &Settings) -> Self {
        Self::checked(page, bus, s, cfg).unwrap_or_default()
    }
    // A failed journal read after Save is not an empty change set.
    pub fn checked(
        page: &Page<'_>,
        bus: &mut impl Call,
        s: &Session,
        cfg: &Settings,
    ) -> Option<Self> {
        Self::checked_with(page, bus, s, cfg, |_, _| {})
    }

    // Render a page's per-row counts from the same journal as its Apply
    // dialog. In particular, do not race two independent uci.changes calls.
    pub fn checked_with(
        page: &Page<'_>,
        bus: &mut impl Call,
        s: &Session,
        cfg: &Settings,
        mut account: impl FnMut(&str, &str),
    ) -> Option<Self> {
        let Ok(data) = s.invoke(bus, "uci", "changes", []) else {
            return None;
        };
        let Some(Json::Object(packages)) = data.get("changes") else {
            return None;
        };
        let mut count = 0;
        let mut list = String::new();
        let mut warnings = Vec::new();
        for (name, changes) in packages {
            let entries = changes.as_array()?;
            if entries.is_empty() {
                continue;
            }
            let package = escape(name);
            let _ = write!(list, "<h5># /etc/config/{package}</h5>");
            let mut added = None;
            for row in entries {
                let edit = row.as_array().unwrap_or_default();
                let Some(markup) = line(&package, edit, added) else {
                    // An unknown operation must not be silently hidden from
                    // a user deciding whether to commit the entire journal.
                    return None;
                };
                account(name, edit.get(1)?.as_str()?);
                list.push_str(&markup);
                if edit.first().and_then(Json::as_str) == Some("add") {
                    added = edit
                        .get(1)
                        .and_then(Json::as_str)
                        .zip(edit.get(2).and_then(Json::as_str));
                }
                if affected(name, edit) {
                    warnings.push(edit.get(1)?.as_str()?);
                }
                count += 1;
            }
        }
        if count == 0 {
            return Some(Self::default());
        }
        let label = page.t("Unsaved Changes");
        let indicator = format!(
            r#"<button type="button" data-indicator="uci-changes" data-clickable="true" data-style="active" aria-haspopup="dialog" aria-label="{label}: {count}" title="{label}: {count}"><span>{label}: </span>{count}</button>"#
        );
        let mut dialog = format!(
            r#"<div id="modal_overlay" tabindex="-1" data-token="{}" data-rollback="{}" data-holdoff="{}" data-timeout="{}" data-display="{}"><div class="modal uci-dialog" role="dialog" aria-modal="true" aria-labelledby="review-title"><h4 id="review-title">{} / {}</h4><div class="cbi-section"><strong>{}</strong><div class="uci-change-legend">"#,
            escape(&s.token),
            cfg.rollback().max(90),
            milliseconds(cfg, "holdoff", 4000),
            milliseconds(cfg, "timeout", 5000),
            milliseconds(cfg, "display", 1500),
            page.t("Configuration"),
            page.t("Changes"),
            page.t("Legend:")
        );
        for (label, icon) in [
            ("Section added", "<ins>&nbsp;</ins>"),
            ("Section removed", "<del>&nbsp;</del>"),
            ("Option changed", "<var><ins>&nbsp;</ins></var>"),
            ("Option removed", "<var><del>&nbsp;</del></var>"),
        ] {
            let _ = write!(
                dialog,
                r#"<div class="uci-change-legend-label">{icon} {}</div>"#,
                page.t(label)
            );
        }
        let _ = write!(
            dialog,
            r#"</div><br><div class="uci-change-list">{list}<br></div><div class="button-row"><button type="button" class="btn cbi-button" data-action="close">{}</button> <div class="cbi-dropdown btn cbi-button cbi-button-positive important" tabindex="0" data-action="apply"><ul tabindex="-1"><li data-value="0" selected="" display="0">{}</li><li data-value="1">{}</li></ul><span class="more" tabindex="-1">···</span><span class="open" tabindex="-1">▾</span><div><input type="hidden" value="0"></div></div> <button type="button" class="btn cbi-button cbi-button-reset" data-action="revert">{}</button></div></div></div>"#,
            page.t("Close"),
            page.t("Save & Apply"),
            page.t("Apply unchecked"),
            page.t("Revert")
        );
        warnings.dedup();
        if !warnings.is_empty() {
            let candidates = escape(&warnings.join(" "));
            let message=page.t("Changes have been made to the existing connection via \"%h\". This could inhibit access to this device. Any IP change requires <strong>connecting to the new IP</strong> within %d seconds to retain the changes.").replace("%d",&cfg.rollback().max(90).to_string());
            let _ = write!(
                dialog,
                r#"<div hidden class="modal alert-message warning" id="connectivity" data-candidates="{candidates}"><h4>{}</h4><p data-message="{message}"></p><div class="button-row"><button type="button" class="btn cbi-button" data-action="close">{}</button> <button type="button" class="btn cbi-button-action important" data-action="checked">{}</button> <button type="button" class="btn cbi-button-negative important" data-action="unchecked">{}</button></div></div>"#,
                page.t("Connectivity change"),
                page.t("Cancel"),
                page.t("Apply checked"),
                page.t("Apply unchecked")
            );
        }
        dialog.push_str(
            r#"<div hidden id="progress" class="modal alert-message notice" role="status""#,
        );
        let _ = write!(
            dialog,
            r#" data-uncertain="{}""#,
            page.label(
                "Confirmation record unavailable. Check the configuration after reload.",
                "未找到确认记录。页面刷新后请核对配置是否生效。",
            )
        );
        for (id, text) in [
            ("revert", "Reverting configuration…"),
            ("reverted", "Changes have been reverted."),
            ("apply", "Starting configuration apply…"),
            ("applied", "Configuration changes applied."),
            ("remaining", "Applying configuration changes… %ds"),
            ("none", "There are no changes to apply"),
            (
                "expired",
                "Failed to confirm apply within %ds, waiting for rollback…",
            ),
            ("offline", "Device unreachable!"),
            ("error", "Apply request failed with status <code>%h</code>"),
            (
                "failed",
                "Revert request failed with status <code>%h</code>",
            ),
        ] {
            let _ = write!(dialog, r#" data-{id}="{}""#, page.t(text));
        }
        let _ = write!(
            dialog,
            r#"><p></p><div class="button-row" hidden><button type="button" class="btn" data-action="close">{}</button> <button type="button" class="btn cbi-button-action important" data-action="revert">{}</button> <button type="button" class="btn cbi-button-negative important" data-action="unchecked">{}</button></div></div></div>"#,
            page.t("Dismiss"),
            page.t("Revert changes"),
            page.t("Apply unchecked")
        );
        Some(Self { indicator, dialog })
    }
}

fn milliseconds(cfg: &Settings, option: &str, default: u32) -> u32 {
    cfg.get("apply", option)
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|n| n.is_finite() && *n >= 0. && *n <= i32::MAX as f64 / 1000.)
        .map_or(default, |n| (n * 1000.).round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn journal_escapes_user_text_not_just_shell_quotes() {
        let edit = parse(r#"["set","cfg05fe63","name","<a>&'"]"#).unwrap();
        let html = line(
            "dhcp",
            edit.as_array().unwrap(),
            Some(("cfg05fe63", "host")),
        )
        .unwrap();
        assert_eq!(
            html,
            "<var><ins>uci set dhcp.@host[-1].name=<strong>'&lt;a&gt;&amp;&#39;&quot;&#39;&quot;&#39;'</strong></ins></var>"
        );
        assert!(!html.contains("<a>"));
    }
    #[test]
    fn connectivity_preflight_follows_the_network_change_filter() {
        for (op, key, value, expected) in [
            ("set", "disabled", "1", true),
            ("set", "disabled", "0", false),
            ("set", "proto", "static", true),
            ("set", "ipaddr", "192.0.2.1", true),
            ("set", "netmask", "255.255.255.0", true),
            ("set", "metric", "9", false),
            ("remove", "ipaddr", "", false),
            ("add", "proto", "static", false),
        ] {
            let edit = [op, "uplink", key, value].map(crate::bus::string);
            assert_eq!(affected("network", &edit), expected);
            assert!(!affected("dhcp", &edit));
        }
    }
    #[test]
    fn malformed_journal_is_not_a_partial_change_list() {
        let unknown = parse(r#"["move","cfg05fe63","host"]"#).unwrap();
        assert!(line("dhcp", unknown.as_array().unwrap(), None).is_none());
    }
}
