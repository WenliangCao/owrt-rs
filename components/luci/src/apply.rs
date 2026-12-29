//! LuCI apply/confirm protocol. Request CSRF, a pending rollback capability
//! and the rpcd session are distinct. "Confirmed" is not a service health
//! check and no mutation is retried on a transport error.

use crate::bus::{Call, Rpc, object, string};
use crate::cgi::{Request, Response, Status};
use crate::session::{PUBLIC, Session, fresh_token, valid_id};
use owrt_ubus::{json::Json, status};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn status_line(code: i32) -> &'static str {
    match code {
        status::OK => "200 OK",
        status::INVALID_COMMAND => "400 Invalid command",
        status::INVALID_ARGUMENT => "400 Invalid argument",
        status::METHOD_NOT_FOUND => "404 Method not found",
        status::NOT_FOUND => "404 Not found",
        status::NO_DATA => "204 No data",
        status::PERMISSION_DENIED => "403 Permission denied",
        status::TIMEOUT => "504 Timeout",
        status::NOT_SUPPORTED => "500 Not supported",
        status::CONNECTION_FAILED => "503 Connection failed",
        status::NO_MEMORY => "500 Out of memory",
        status::PARSE_ERROR => "400 Parse error",
        status::SYSTEM_ERROR => "500 System error",
        _ => "500 Unknown error",
    }
}

fn result(code: i32) -> Response {
    let mut response = Response::empty(Status::Ubus(code));
    if code != status::NO_DATA {
        response.mime = "text/plain";
        response.body = status_line(code).as_bytes()[4..].to_vec();
    }
    response
}

fn now() -> Rpc<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .map_err(|_| status::SYSTEM_ERROR)
}

fn pending(bus: &mut impl Call, data: Json) -> Rpc<()> {
    bus.call(
        "session",
        "set",
        object([
            ("ubus_rpc_session", string(PUBLIC)),
            ("values", object([("rollback", data)])),
        ]),
    )?;
    Ok(())
}

fn checked(bus: &mut impl Call, id: &str, timeout: i64) -> Rpc<String> {
    let token = fresh_token()?;
    let timeout = timeout.max(90);
    bus.call(
        "uci",
        "apply",
        object([
            ("ubus_rpc_session", string(id)),
            ("timeout", Json::Int(timeout)),
            ("rollback", Json::Bool(true)),
        ]),
    )?;
    // Never report a token that was not installed. rpcd's own timer remains
    // authoritative if the transport dies after the preceding call.
    let deadline = now()?.saturating_add(timeout);
    pending(
        bus,
        object([
            ("token", string(&token)),
            ("session", string(id)),
            ("timeout", Json::Int(deadline)),
        ]),
    )?;
    Ok(token)
}

fn confirm(bus: &mut impl Call, token: Option<&str>, time: i64) -> Rpc<()> {
    let data = bus.call(
        "session",
        "get",
        object([
            ("ubus_rpc_session", string(PUBLIC)),
            ("keys", Json::Array(vec![string("rollback")])),
        ]),
    )?;
    let state = data
        .get("values")
        .and_then(|v| v.get("rollback"))
        .ok_or(status::NO_DATA)?;
    let Some(Json::Int(until)) = state.get("timeout") else {
        return Err(status::NO_DATA);
    };
    let expected = state
        .get("token")
        .and_then(Json::as_str)
        .filter(|s| valid_id(s))
        .ok_or(status::NO_DATA)?;
    let id = state
        .get("session")
        .and_then(Json::as_str)
        .filter(|s| valid_id(s))
        .ok_or(status::NO_DATA)?;
    if *until < time {
        return Err(status::NO_DATA);
    }
    if token != Some(expected) {
        return Err(status::PERMISSION_DENIED);
    }
    bus.call("uci", "confirm", object([("ubus_rpc_session", string(id))]))?;
    pending(bus, object([]))
}

fn changes(bus: &mut impl Call, id: &str, commit: bool) -> Rpc<()> {
    let data = bus.call("uci", "changes", object([("ubus_rpc_session", string(id))]))?;
    let Some(Json::Object(changes)) = data.get("changes") else {
        return Err(status::NO_DATA);
    };
    let method = if commit { "commit" } else { "revert" };
    for (config, _) in changes {
        bus.call(
            "uci",
            method,
            object([("ubus_rpc_session", string(id)), ("config", string(config))]),
        )?;
    }
    if commit {
        bus.call(
            "uci",
            "apply",
            object([
                ("ubus_rpc_session", string(id)),
                ("rollback", Json::Bool(false)),
            ]),
        )?;
    }
    Ok(())
}

pub fn handle(
    bus: &mut impl Call,
    action: &str,
    req: &Request,
    session: Option<&Session>,
    timeout: i64,
) -> Response {
    if action == "confirm" {
        return result(
            now()
                .and_then(|t| confirm(bus, req.value("token"), t))
                .err()
                .unwrap_or(0),
        );
    }
    let Some(session) = session else {
        return Response::empty(Status::Forbidden).header("x-luci-login-required", "yes");
    };
    if req.method != "POST" {
        return Response::empty(Status::Method).header("allow", "POST");
    }
    if req.value("token") != Some(session.token.as_str()) {
        return Response::empty(Status::Forbidden);
    }
    match action {
        "apply_rollback" => match checked(bus, &session.id, timeout) {
            Ok(token) => Response::json(object([("token", string(token))]).to_bytes()),
            Err(code) => result(code),
        },
        "revert" | "apply_unchecked" => result(
            changes(bus, &session.id, action == "apply_unchecked")
                .err()
                .unwrap_or(0),
        ),
        _ => Response::empty(Status::NotFound),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SID: &str = "1234567890abcdef1234567890abcdef";
    const TOKEN: &str = "fedcba0987654321fedcba0987654321";
    #[derive(Default)]
    struct Mock {
        ops: Vec<String>,
        fail: Option<usize>,
    }
    impl Call for Mock {
        fn call(&mut self, object_name: &str, method: &str, args: Json) -> Rpc<Json> {
            self.ops.push(format!("{object_name}.{method}"));
            if self.fail == Some(self.ops.len()) {
                return Err(status::TIMEOUT);
            }
            match (object_name, method) {
                ("session", "get") => Ok(object([(
                    "values",
                    object([(
                        "rollback",
                        object([
                            ("session", string(SID)),
                            ("token", string(TOKEN)),
                            ("timeout", Json::Int(50)),
                        ]),
                    )]),
                )])),
                ("uci", "changes") => Ok(object([(
                    "changes",
                    object([("system", Json::Null), ("dhcp", Json::Null)]),
                )])),
                ("uci", "confirm") => {
                    assert_eq!(args.get("ubus_rpc_session"), Some(&string(SID)));
                    Ok(Json::Null)
                }
                _ => Ok(Json::Null),
            }
        }
    }

    #[test]
    fn only_a_current_capability_confirms_the_recorded_owner() {
        for (token, time, error) in [
            (None, 49, Some(status::PERMISSION_DENIED)),
            (Some(SID), 49, Some(status::PERMISSION_DENIED)),
            (Some(TOKEN), 51, Some(status::NO_DATA)),
            (Some(TOKEN), 50, None),
        ] {
            let mut bus = Mock::default();
            assert_eq!(confirm(&mut bus, token, time).err(), error);
            assert_eq!(bus.ops.len(), if error.is_none() { 3 } else { 1 });
        }
    }
    #[test]
    fn failed_second_revert_leaves_a_partial_journal() {
        let mut bus = Mock {
            fail: Some(3),
            ..Mock::default()
        };
        assert_eq!(changes(&mut bus, SID, false), Err(status::TIMEOUT));
        assert_eq!(bus.ops, ["uci.changes", "uci.revert", "uci.revert"]);
    }
    #[test]
    fn do_not_publish_on_lost_pending_store_or_replay_a_commit() {
        let mut bus = Mock {
            fail: Some(2),
            ..Mock::default()
        };
        assert_eq!(checked(&mut bus, SID, 90), Err(status::TIMEOUT));
        assert_eq!(bus.ops, ["uci.apply", "session.set"]);
        bus.ops.clear();
        assert_eq!(changes(&mut bus, SID, true), Err(status::TIMEOUT));
        assert_eq!(bus.ops, ["uci.changes", "uci.commit"]);
        bus = Mock::default();
        changes(&mut bus, SID, false).unwrap();
        assert_eq!(bus.ops, ["uci.changes", "uci.revert", "uci.revert"]);
    }
}
