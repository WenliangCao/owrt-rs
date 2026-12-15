//! A method acknowledgement is neither evidence of shutdown nor evidence
//! that a particular boot completed. The request is never retried here.
use crate::{
    bus::{Call, object},
    cgi::{Request, Response, Status},
    config::Settings,
    page::{Page, escape},
    session::Session,
};
use owrt_ubus::json::Json;
use std::fmt::Write as _;

pub const PATH: &str = "admin/system/reboot";

fn request(bus: &mut impl Call, s: &Session) -> Result<i32, Status> {
    let reply = s
        .invoke(bus, "system", "reboot", [])
        .map_err(Status::Ubus)?;
    match &reply {
        // procd returns a successful status without a data message.
        Json::Null => Ok(0),
        Json::Object(fields) if fields.is_empty() => Ok(0),
        _ => match reply.get("result") {
            Some(Json::Int(n)) => i32::try_from(*n).map_err(|_| Status::Unavailable),
            _ => Err(Status::Unavailable),
        },
    }
}

pub fn submit(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Response, Status> {
    if !writable {
        return Err(Status::Forbidden);
    }
    if req.submission(&s.token, "action")? != "reboot" {
        return Err(Status::Bad);
    }
    let code = request(bus, s)?;
    Ok(Response::json(
        object([("result", Json::Int(code.into()))]).to_bytes(),
    ))
}

pub fn view(page: &Page, s: &Session, cfg: &Settings, writable: bool, dirty: bool) -> String {
    let interval = cfg
        .get("main", "pollinterval")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|n| *n > 0 && *n <= 86400)
        .unwrap_or(5);
    let mut out = format!(
        r#"<div id="view" data-reboot data-token="{}" data-interval="{interval}""#,
        escape(&s.token)
    );
    for (name, text) in [
        ("title", "Rebooting…"),
        ("waiting", "Waiting for device..."),
        ("late", "Device unreachable! Still waiting for device..."),
        ("rejected", "The reboot command failed with code %d"),
        ("denied", "Permission denied"),
        ("failure", "Command failed"),
        ("dismiss", "Dismiss"),
    ] {
        let _ = write!(out, r#" data-{name}="{}""#, page.t(text));
    }
    let _ = write!(
        out,
        "><h2>{}</h2><p>{}</p>",
        page.t("Reboot"),
        page.t("Reboots the operating system of your device")
    );
    if dirty {
        let _ = write!(
            out,
            r#"<p class="alert-message warning">{}</p>"#,
            page.t("Warning: There are unsaved changes that will get lost on reboot!")
        );
    }
    let disabled = if writable { "" } else { " disabled" };
    let _ = write!(
        out,
        r#"<hr><button class="cbi-button cbi-button-action important"{disabled}>{}</button></div>"#,
        page.t("Perform reboot")
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Rpc, string};
    use owrt_ubus::status;
    struct Sink {
        allowed: bool,
        reply: Option<Rpc<Json>>,
    }
    impl Call for Sink {
        fn call(&mut self, obj: &str, method: &str, args: Json) -> Rpc<Json> {
            match (obj, method) {
                ("session", "access") => {
                    assert_eq!(args.get("object"), Some(&string("system")));
                    assert_eq!(args.get("function"), Some(&string("reboot")));
                    Ok(object([("access", Json::Bool(self.allowed))]))
                }
                ("system", "reboot") => {
                    assert_eq!(args, object([("ubus_rpc_session", string("fixture"))]));
                    self.reply.take().expect("a single RPC only")
                }
                _ => panic!("unexpected operation"),
            }
        }
    }
    fn session() -> Session {
        Session {
            id: "fixture".into(),
            token: "test".into(),
            acl: Json::Null,
        }
    }

    #[test]
    fn a_denied_method_never_reaches_the_service() {
        let mut sink = Sink {
            allowed: false,
            reply: None,
        };
        assert_eq!(
            request(&mut sink, &session()),
            Err(Status::Ubus(status::PERMISSION_DENIED))
        );
    }
    #[test]
    fn acknowledgements_do_not_include_errors_or_malformed_replies() {
        for (reply, want) in [
            (Ok(Json::Null), Ok(0)),
            (Ok(object([])), Ok(0)),
            (Ok(object([("result", Json::Int(0))])), Ok(0)),
            (Ok(object([("result", Json::Int(7))])), Ok(7)),
            (
                Ok(object([("result", string("0"))])),
                Err(Status::Unavailable),
            ),
            (
                Ok(object([("other", Json::Int(0))])),
                Err(Status::Unavailable),
            ),
            (Ok(Json::Bool(false)), Err(Status::Unavailable)),
            (
                Err(status::PERMISSION_DENIED),
                Err(Status::Ubus(status::PERMISSION_DENIED)),
            ),
            (Err(status::TIMEOUT), Err(Status::Ubus(status::TIMEOUT))),
            (
                Err(status::CONNECTION_FAILED),
                Err(Status::Ubus(status::CONNECTION_FAILED)),
            ),
        ] {
            let mut sink = Sink {
                allowed: true,
                reply: Some(reply),
            };
            assert_eq!(request(&mut sink, &session()), want);
            assert!(sink.reply.is_none());
        }
    }
}
