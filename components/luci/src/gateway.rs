//! LuCI's CGI fallback JSON-RPC endpoint (not uhttpd's /ubus listener).
//! Resolve the effective session once per call, authorize the *same* object
//! and method, then add exactly one server-owned ubus_rpc_session.

use crate::bus::{Bus, Call, object, string};
use crate::cgi::{Response, Status};
use crate::session::{PUBLIC, Session, allowed, valid_id};
use owrt_ubus::{
    convert,
    json::{self, Json},
};

fn answer(id: &Json, kind: &str, value: Json) -> Json {
    object([
        ("jsonrpc", string("2.0")),
        ("id", id.clone()),
        (kind, value),
    ])
}
fn error(id: &Json, code: i64, message: &str) -> Json {
    answer(
        id,
        "error",
        object([("code", Json::Int(code)), ("message", string(message))]),
    )
}

fn encodable(value: &Json) -> bool {
    match value {
        Json::Object(fields) => fields.iter().all(|(name, item)| {
            name.len() < u16::MAX as usize && !name.contains('\0') && encodable(item)
        }),
        Json::Array(items) => items.iter().all(encodable),
        Json::Str(s) => !s.contains('\0'),
        Json::Bytes(_) => false,
        _ => true,
    }
}

fn invoke(bus: &mut impl Call, id: &Json, params: &[Json], session: Option<&Session>) -> Json {
    let [Json::Str(sid), Json::Str(obj), Json::Str(method), rest @ ..] = params else {
        return error(&Json::Null, -32600, "Invalid parameters");
    };
    let args = match rest.first() {
        Some(Json::Object(items)) if !items.iter().any(|(k, _)| k == "ubus_rpc_session") => {
            items.clone()
        }
        None | Some(Json::Null) => vec![],
        _ => return error(id, -32602, "Invalid parameters"),
    };
    let sid = if sid == PUBLIC {
        session.map_or(PUBLIC, |s| &s.id)
    } else {
        sid
    };
    if (sid != PUBLIC && !valid_id(sid)) || !allowed(bus, sid, obj, method) {
        return error(id, -32002, "Access denied");
    }
    let mut args = args;
    args.push(("ubus_rpc_session".into(), string(sid)));
    let values = match bus.call(obj, method, Json::Object(args)) {
        Ok(Json::Null) => vec![Json::Int(0)],
        Ok(value) => vec![Json::Int(0), value],
        Err(code) => vec![Json::Int(i64::from(code))],
    };
    answer(id, "result", Json::Array(values))
}

pub(crate) fn signature(raw: &[u8]) -> Option<Json> {
    let Json::Object(mut methods) = convert::fields_to_json(raw).ok()? else {
        return None;
    };
    methods.retain_mut(|(_, method)| {
        let Json::Object(params) = method else {
            return false;
        };
        for (_, param) in params.iter_mut() {
            *param = string(match param {
                Json::Int(1) => "array",
                Json::Int(2) => "object",
                Json::Int(3) => "string",
                Json::Int(5) => "number",
                Json::Int(7) => "boolean",
                Json::Int(8) => "double",
                _ => "unknown",
            });
        }
        !params.is_empty()
    });
    (!methods.is_empty()).then_some(Json::Object(methods))
}

fn request(bus: &mut Bus, req: &Json, session: Option<&Session>) -> Json {
    let id = req.get("id").unwrap_or(&Json::Null);
    let method = req.get("method").and_then(Json::as_str);
    if method.is_none()
        || req.get("jsonrpc").and_then(Json::as_str) != Some("2.0")
        || id == &Json::Null
    {
        return error(&Json::Null, -32600, "Invalid request");
    }
    if !encodable(req) {
        return error(id, -32602, "Invalid parameters");
    }
    let params = match req.get("params") {
        Some(Json::Array(items)) => items.as_slice(),
        None | Some(Json::Null) => &[],
        _ => return error(id, -32602, "Invalid parameters"),
    };
    match method {
        Some("call") => invoke(bus, id, params, session),
        Some("list") => {
            if params.is_empty() {
                let Ok(entries) = bus.list(None) else {
                    return error(id, -32603, "Internal error");
                };
                return answer(
                    id,
                    "result",
                    Json::Array(entries.into_iter().map(|e| string(e.path)).collect()),
                );
            }
            if params.len() > 128 {
                return error(id, -32602, "Invalid parameters");
            }
            let mut rows = Vec::new();
            for param in params {
                let Some(name) = param.as_str() else {
                    return error(id, -32602, "Invalid parameters");
                };
                if rows.iter().any(|(seen, _)| seen == name) {
                    continue;
                }
                if let Ok(entries) = bus.list(Some(name))
                    && let Some(entry) = entries.first()
                    && let Some(spec) = signature(&entry.signature)
                {
                    rows.push((name.to_owned(), spec));
                }
            }
            answer(id, "result", Json::Object(rows))
        }
        _ => error(id, -32601, "Method not found"),
    }
}

pub fn handle(bus: &mut Bus, body: &[u8], session: Option<&Session>) -> Response {
    let response = match json::parse_unique(body) {
        Ok(one @ Json::Object(_)) => request(bus, &one, session).to_bytes(),
        Ok(Json::Array(entries)) if entries.len() <= 128 => {
            let mut payload = vec![b'['];
            for (idx, req) in entries.iter().enumerate() {
                if idx != 0 {
                    payload.push(b',');
                }
                request(bus, req, session).append_to(&mut payload);
                if payload.len() > 4 << 20 {
                    return Response::empty(Status::TooLarge);
                }
            }
            payload.push(b']');
            payload
        }
        Ok(Json::Array(_)) => return Response::empty(Status::TooLarge),
        _ => error(&Json::Null, -32700, "Parse error").to_bytes(),
    };
    Response::json(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Rpc;
    #[derive(Default)]
    struct Gate {
        n: usize,
        allow: bool,
    }
    impl Call for Gate {
        fn call(&mut self, obj: &str, method: &str, args: Json) -> Rpc<Json> {
            self.n += 1;
            assert_eq!(args.get("ubus_rpc_session"), Some(&string(PUBLIC)));
            if self.n == 1 {
                assert_eq!((obj, method), ("session", "access"));
                assert_eq!(args.get("object"), Some(&string("system")));
                assert_eq!(args.get("function"), Some(&string("board")));
                return Ok(object([("access", Json::Bool(self.allow))]));
            }
            assert_eq!((obj, method), ("system", "board"));
            Ok(Json::Null)
        }
    }
    #[test]
    fn denied_or_session_impersonating_calls_never_reach_the_method() {
        let mut bus = Gate::default();
        let mut params = vec![
            string(PUBLIC),
            string("system"),
            string("board"),
            object([("ubus_rpc_session", string(PUBLIC))]),
        ];
        let id = Json::Int(8);
        assert!(invoke(&mut bus, &id, &params, None).get("error").is_some());
        assert_eq!(bus.n, 0);
        params.pop();
        assert!(invoke(&mut bus, &id, &params, None).get("error").is_some());
        assert_eq!(bus.n, 1);
        let mut bus = Gate { allow: true, n: 0 };
        assert_eq!(
            invoke(&mut bus, &id, &params, None).get("result"),
            Some(&Json::Array(vec![Json::Int(0)]))
        );
        assert_eq!(bus.n, 2);
        assert!(!encodable(&object([("ubus_rpc_session\0x", Json::Null)])));
    }
}
