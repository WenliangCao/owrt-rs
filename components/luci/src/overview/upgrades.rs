//! The Status overview's ASU include is a once-per-document preference,
//! not another branch of the recurring system snapshot.
use super::{config, field};
use crate::{
    bus::{Call, object, string},
    cgi::{Status, edit_lock},
    page::{Page, escape},
    session::Session,
};
use owrt_ubus::json::Json;
use std::fmt::Write as _;

const PACKAGE: &str = "attendedsysupgrade";
const OPTION: &str = "login_check_for_upgrades";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preference {
    Unset,
    Enabled,
    Disabled,
}

impl Preference {
    fn read(cfg: &Json) -> Option<Self> {
        // This include deliberately addresses the named client. It is
        // not get_first(client), as used by the separate build page.
        let client = cfg.get("client")?;
        if field(client, ".type") != "client" {
            return None;
        }
        Some(match client.get(OPTION) {
            None => Self::Unset,
            Some(Json::Str(v))
                if ["1", "on", "true", "yes", "enabled"]
                    .iter()
                    .any(|word| v.eq_ignore_ascii_case(word)) =>
            {
                Self::Enabled
            }
            _ => Self::Disabled,
        })
    }

    fn transition(self, action: &str) -> Option<&'static str> {
        match (self, action) {
            (Self::Unset, "enable") => Some("1"),
            (Self::Unset, "disable") | (Self::Enabled, "stop") => Some("0"),
            _ => None,
        }
    }
}

fn can_write(bus: &mut impl Call, s: &Session) -> bool {
    s.has(bus, "uci", PACKAGE, "write") && s.permits(bus, "uci", "set")
}

pub fn update(
    bus: &mut impl Call,
    s: &Session,
    action: &str,
    writable: bool,
) -> Result<(), Status> {
    if !writable || !can_write(bus, s) {
        return Err(Status::Forbidden);
    }
    let _guard = edit_lock()?;
    let value = Preference::read(&config(bus, s, PACKAGE))
        .and_then(|current| current.transition(action))
        .ok_or(Status::Bad)?;
    s.invoke(
        bus,
        "uci",
        "set",
        [
            ("config", string(PACKAGE)),
            ("section", string("client")),
            ("values", object([(OPTION, string(value))])),
        ],
    )
    .map_err(Status::Ubus)?;
    let readback = config(bus, s, PACKAGE);
    if readback
        .get("client")
        .and_then(|row| row.get(OPTION))
        .and_then(Json::as_str)
        != Some(value)
    {
        return Err(Status::Unavailable);
    }
    Ok(())
}

fn button(action: &str, token: Option<&str>, label: &str) -> String {
    match token {
        Some(token) => format!(
            r#"<div class="btn" data-upgrades="{action}" data-token="{}">{label}</div>"#,
            escape(token)
        ),
        None => format!(r#"<div class="btn" aria-disabled="true">{label}</div>"#),
    }
}

pub fn append(
    out: &mut String,
    page: &Page<'_>,
    bus: &mut impl Call,
    s: &Session,
    board: &Json,
    writable: bool,
) {
    let Some(pref) = Preference::read(&config(bus, s, PACKAGE)) else {
        return;
    };
    if pref == Preference::Disabled {
        return;
    }
    let token = (writable && can_write(bus, s)).then_some(s.token.as_str());
    if pref == Preference::Unset {
        if token.is_some() {
            let _ = write!(out, r#"<template id="upgrade-check"><div class="modal upgrade-question" role="dialog" aria-modal="true"><h4>{}</h4><p>{}</p><p>{}</p><p>{}</p><div class="right">{}{}<div class="btn" data-skip>{}</div></div></div></template>"#,
                page.t("Check online for firmware upgrades"),
                page.t("Checking for firmware upgrades requires access to several files on the downloads site, so requires internet access."),
                page.t("The check will be performed every time the Status -> Overview page is loaded."),
                page.t("You have not yet specified a preference for this setting. Once set, this dialog will not be shown again, but you can go to System -> Attended Sysupgrade configuration to change the setting."),
                button("enable",token,&page.t("Yes, enable checking")),
                button("disable",token,&page.t("No, disable checking")),
                page.t("Close"));
        }
        return;
    }
    if !s.permits(bus, "system", "board") {
        return;
    }
    let Some(release) = board.get("release") else {
        return;
    };
    let _ = write!(
        out,
        r#"<template id="upgrade-check" data-target="{}" data-board="{}" data-current="{}"><div class="alert-message fade-in notice" style="display:flex"><div style="flex:10"><h4>{}</h4><p data-release>{}</p><table class="table"><tr class="tr"><th class="th"></th><th class="th">{}</th><th class="th">{}</th></tr>"#,
        escape(field(release, "target")),
        escape(field(board, "board_name")),
        escape(field(release, "version")),
        page.t("New Firmware Available"),
        page.t("A new %s version of OpenWrt is available:"),
        page.t("Current"),
        page.t("Available")
    );
    for (label, key, current) in [
        ("Firmware Version", "version", field(release, "version")),
        ("Revision", "revision", field(release, "revision")),
        ("Kernel Version", "kernel", field(board, "kernel")),
    ] {
        let _ = write!(
            out,
            r#"<tr class="tr"><td class="td left" width="33%">{}</td><td class="td left">{}</td><td class="td left" data-{key}></td></tr>"#,
            page.t(label),
            escape(if current.is_empty() { "?" } else { current })
        );
    }
    let _ = write!(
        out,
        r#"</table><p>{} <a href="/cgi-bin/luci/admin/system/attendedsysupgrade">{}</a> {} <a data-notes rel="noreferrer">{}</a></p>{}</div><div style="flex:1 1 auto; display:flex"><button class="btn" style="margin-left:auto; margin-top:auto" data-dismiss>{}</button></div></div></template>"#,
        page.t("Check"),
        page.t("Attended Sysupgrade"),
        page.t("and"),
        page.t("release notes"),
        button("stop", token, &page.t("Stop showing upgrade alerts")),
        page.t("Dismiss")
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_named_section_owns_a_preference() {
        let row = object([(".type", string("client")), (OPTION, string("YeS"))]);
        assert_eq!(Preference::read(&object([("other", row.clone())])), None);
        assert_eq!(
            Preference::read(&object([("client", row)])),
            Some(Preference::Enabled)
        );
        let cfg = object([(
            "client",
            object([(".type", string("client")), (OPTION, string("0"))]),
        )]);
        assert_eq!(Preference::read(&cfg), Some(Preference::Disabled));
    }
    #[test]
    fn a_late_dialog_cannot_change_an_existing_choice() {
        use Preference::*;
        for state in [Unset, Enabled, Disabled] {
            assert_eq!(state.transition("enable"), (state == Unset).then_some("1"));
            assert_eq!(state.transition("disable"), (state == Unset).then_some("0"));
            assert_eq!(state.transition("stop"), (state == Enabled).then_some("0"));
            assert_eq!(state.transition("set"), None);
        }
    }
}
