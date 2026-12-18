//! The router password form is an immediate operation, not a UCI edit.
//! Keep the target fixed and the result independent of the RPC payload.
use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status},
    page::{Page, escape},
    session::Session,
};
use owrt_ubus::json::Json;
use std::fmt::Write as _;

pub const PATH: &str = "admin/system/admin/password";

fn change(bus: &mut impl Call, session: &Session, value: &str) -> Result<bool, Status> {
    // The passwd backend reads two lines, not arbitrary binary strings.
    if value.is_empty() || value.contains(['\0', '\r', '\n']) {
        return Err(Status::Bad);
    }
    let result = session
        .invoke(
            bus,
            "luci",
            "setPassword",
            [("username", string("root")), ("password", string(value))],
        )
        .map_err(Status::Ubus)?;
    match result.get("result") {
        Some(Json::Bool(ok)) => Ok(*ok),
        _ => Err(Status::Unavailable),
    }
}

pub fn submit(
    request: &Request,
    bus: &mut impl Call,
    session: &Session,
    writable: bool,
) -> Result<Response, Status> {
    if !writable {
        return Err(Status::Forbidden);
    }
    let value = request.submission(&session.token, "password")?;
    let changed = change(bus, session, value)?;
    Ok(Response::json(Json::Bool(changed).to_bytes()))
}

pub fn view(page: &Page, session: &Session, writable: bool) -> String {
    let mut out = format!(
        r#"<div id="view" data-identity data-token="{}""#,
        escape(&session.token)
    );
    for (key, text) in [
        ("dismiss", "Dismiss"),
        ("strength", "Password strength"),
        ("short", "More Characters"),
        ("weak", "Weak"),
        ("medium", "Medium"),
        ("strong", "Strong"),
        (
            "mismatch",
            "Given password confirmation did not match, password not changed!",
        ),
        (
            "success",
            "The system password has been successfully changed.",
        ),
        ("failure", "Failed to change the system password."),
        ("unknown", "Request timeout"),
    ] {
        let _ = write!(out, r#" data-{key}="{}""#, page.t(text));
    }
    let _ = write!(
        out,
        r#"><div id="cbi-json" class="cbi-map"><h2 name="content">{}</h2><div class="cbi-map-descr">{}</div><div class="cbi-section"><div id="cbi-json-password" class="cbi-section-node" data-section-id="password">"#,
        page.t("Router Password"),
        page.t("Changes the administrator password for accessing the device")
    );
    let disabled = if writable { "" } else { " disabled" };
    let toggle = page.t("Reveal/hide password");
    for (name, title) in [("pw1", "Password"), ("pw2", "Confirmation")] {
        let key = format!("cbid.json.password.{name}");
        let _ = write!(
            out,
            r#"<div class="cbi-value" id="cbi-json-password-{name}" data-field="{key}" data-name="{name}"><label class="cbi-value-title" for="widget.{key}">{}</label><div class="cbi-value-field"><div id="{key}"><div class="control-group"><input id="widget.{key}" type="password" class="cbi-input-password" autocomplete="new-password"{disabled}><button class="cbi-button cbi-button-neutral" title="{toggle}" aria-label="{toggle}">∗</button></div></div>"#,
            page.t(title)
        );
        if name == "pw2" {
            out.push_str(r#"<div class="cbi-value-description"></div>"#);
        }
        out.push_str("</div></div>");
    }
    let _ = write!(
        out,
        r#"</div></div></div><div class="cbi-page-actions"> <button class="cbi-button cbi-button-save"{disabled}>{}</button> </div></div>"#,
        page.t("Save")
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Rpc, object};
    use owrt_ubus::status;

    struct Probe {
        permitted: bool,
        reply: Rpc<Json>,
        calls: usize,
    }
    impl Call for Probe {
        fn call(&mut self, obj: &str, method: &str, args: Json) -> Rpc<Json> {
            self.calls += 1;
            assert_eq!(args.get("ubus_rpc_session"), Some(&string("test")));
            if (obj, method) == ("session", "access") {
                assert_eq!(args.get("function"), Some(&string("setPassword")));
                assert_eq!(args.get("object"), Some(&string("luci")));
                return Ok(object([("access", Json::Bool(self.permitted))]));
            }
            assert_eq!((obj, method), ("luci", "setPassword"));
            assert_eq!(args.get("username"), Some(&string("root")));
            assert_eq!(args.get("password"), Some(&string(" +&=🦀 ")));
            self.reply.clone()
        }
    }
    #[test]
    fn single_attempt_no_default_value_no_inferred_success() {
        let session = Session {
            id: "test".into(),
            token: String::new(),
            acl: Json::Null,
        };
        let mut probe = Probe {
            permitted: false,
            reply: Ok(Json::Null),
            calls: 0,
        };
        for bad in ["", "a\r", "b\nc", "d\0e"] {
            assert_eq!(change(&mut probe, &session, bad), Err(Status::Bad));
        }
        assert_eq!(probe.calls, 0);
        let submit = |p: &mut Probe| change(p, &session, " +&=🦀 ");
        assert_eq!(
            submit(&mut probe),
            Err(Status::Ubus(status::PERMISSION_DENIED))
        );
        assert_eq!(probe.calls, 1);
        probe.permitted = true;
        for (reply, result) in [
            (Ok(object([("result", Json::Bool(true))])), Ok(true)),
            (Ok(object([("result", Json::Bool(false))])), Ok(false)),
            (
                Ok(object([("result", string("true"))])),
                Err(Status::Unavailable),
            ),
            (Err(status::TIMEOUT), Err(Status::Ubus(status::TIMEOUT))),
        ] {
            probe.calls = 0;
            probe.reply = reply;
            assert_eq!(submit(&mut probe), result);
            assert_eq!(probe.calls, 2);
        }
    }
}
