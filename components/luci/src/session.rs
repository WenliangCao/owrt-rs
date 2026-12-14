//! rpcd owns identities and permissions. A cookie alone is never authority.
//! New sessions receive a fresh request token; only issue a cookie after a
//! successful readback. The public rollback channel is not a login session.

use crate::bus::{Call, Rpc, object, string};
use crate::cgi::{ROOT, Request, Response};
use owrt_ubus::{json::Json, status};
use rustix::rand::{GetRandomFlags, getrandom};
use std::os::unix::net::UnixDatagram;

pub const PUBLIC: &str = "00000000000000000000000000000000";

pub fn fresh_token() -> Rpc<String> {
    let mut random = [0u8; 16];
    let size =
        getrandom(&mut random[..], GetRandomFlags::empty()).map_err(|_| status::SYSTEM_ERROR)?;
    if size != random.len() {
        return Err(status::SYSTEM_ERROR);
    }
    let mut token = String::with_capacity(32);
    let digits = b"0123456789abcdef";
    for b in random {
        token.push(digits[(b >> 4) as usize] as char);
        token.push(digits[(b & 15) as usize] as char);
    }
    Ok(token)
}

pub fn valid_id(s: &str) -> bool {
    s != PUBLIC && s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub struct Session {
    pub id: String,
    pub token: String,
    pub acl: Json,
}

fn audit(accepted: bool, name: &str) {
    // AUTHPRIV facility; no passwords, tokens, cookies or unfiltered control bytes.
    let priority = if accepted { 86 } else { 84 };
    let label = if accepted { "accepted" } else { "failed" };
    let name: String = name
        .chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let peer = std::env::var("REMOTE_ADDR")
        .ok()
        .and_then(|s| s.parse::<std::net::IpAddr>().ok())
        .map_or_else(|| "?".to_owned(), |v| v.to_string());
    if let Ok(sock) = UnixDatagram::unbound()
        && sock.set_nonblocking(true).is_ok()
    {
        let line = format!("<{priority}>luci-rs: {label} login for {name} from {peer}");
        let _ = sock.send_to(line.as_bytes(), "/dev/log");
    }
}

impl Session {
    fn retrieve(bus: &mut impl Call, id: &str) -> Rpc<Self> {
        if !valid_id(id) {
            return Err(status::PERMISSION_DENIED);
        }
        let args = object([("ubus_rpc_session", string(id))]);
        let data = bus.call("session", "get", args.clone())?;
        let token = data
            .get("values")
            .and_then(|v| v.get("token"))
            .and_then(Json::as_str)
            .filter(|s| valid_id(s))
            .ok_or(status::PERMISSION_DENIED)?
            .to_owned();
        let acl = bus.call("session", "access", args)?;
        Ok(Self {
            id: id.to_owned(),
            token,
            acl,
        })
    }

    pub fn restore(bus: &mut impl Call, request: &Request) -> Option<Self> {
        ["sysauth_https", "sysauth_http"]
            .into_iter()
            .filter_map(|name| request.cookie(name))
            .find_map(|sid| Self::retrieve(bus, sid).ok())
    }

    pub fn login(bus: &mut impl Call, user: String, pass: String, timeout: i64) -> Rpc<Self> {
        // Resolve entropy before creating any server-side state.
        let token = fresh_token()?;
        let login = bus.call(
            "session",
            "login",
            object([
                ("username", string(&user)),
                ("password", string(pass)),
                ("timeout", Json::Int(timeout)),
            ]),
        );
        let Some(id) = login
            .as_ref()
            .ok()
            .and_then(|r| r.get("ubus_rpc_session"))
            .and_then(Json::as_str)
            .filter(|s| valid_id(s))
        else {
            audit(false, &user);
            return Err(login.err().unwrap_or(status::PERMISSION_DENIED));
        };
        let setup = bus
            .call(
                "session",
                "set",
                object([
                    ("ubus_rpc_session", string(id)),
                    ("values", object([("token", string(&token))])),
                ]),
            )
            .and_then(|_| Self::retrieve(bus, id))
            .and_then(|session| {
                if session.token != token {
                    Err(status::PERMISSION_DENIED)
                } else {
                    Ok(session)
                }
            });
        if setup.is_err() {
            let _ = bus.call(
                "session",
                "destroy",
                object([("ubus_rpc_session", string(id))]),
            );
        }
        audit(setup.is_ok(), &user);
        setup
    }

    pub fn redirect(&self, request: &Request) -> Response {
        let (cookie, extra) = if request.secure {
            ("sysauth_https", "; secure")
        } else {
            ("sysauth_http", "")
        };
        Response::redirect(&request.path).header(
            "set-cookie",
            format!(
                "{cookie}={}; path={ROOT}/; SameSite=strict; HttpOnly{extra}",
                self.id
            ),
        )
    }

    pub fn logout(self, bus: &mut impl Call, request: &Request) -> Rpc<Response> {
        bus.call(
            "session",
            "destroy",
            object([("ubus_rpc_session", string(self.id))]),
        )?;
        let cookie = if request.secure {
            "sysauth_https"
        } else {
            "sysauth_http"
        };
        Ok(Response::redirect("").header(
            "set-cookie",
            format!("{cookie}=; expires=Thu, 01 Jan 1970 01:00:00 GMT; path={ROOT}/"),
        ))
    }

    /// A data source is always accessed as the current session, even
    /// after a menu ACL check. rpcd must still enforce path/config ACLs.
    pub fn invoke<const N: usize>(
        &self,
        bus: &mut impl Call,
        obj: &str,
        method: &str,
        args: [(&str, Json); N],
    ) -> Rpc<Json> {
        if args.iter().any(|(k, _)| *k == "ubus_rpc_session") || !self.permits(bus, obj, method) {
            return Err(status::PERMISSION_DENIED);
        }
        let mut data = Vec::with_capacity(N + 1);
        data.push(("ubus_rpc_session".into(), string(&self.id)));
        data.extend(args.into_iter().map(|(k, v)| (k.to_owned(), v)));
        bus.call(obj, method, Json::Object(data))
    }

    pub fn has(&self, bus: &mut impl Call, scope: &str, obj: &str, method: &str) -> bool {
        scoped(bus, &self.id, scope, obj, method)
    }

    pub fn permits(&self, bus: &mut impl Call, obj: &str, method: &str) -> bool {
        allowed(bus, &self.id, obj, method)
    }
}

pub fn allowed(bus: &mut impl Call, id: &str, obj: &str, method: &str) -> bool {
    scoped(bus, id, "ubus", obj, method)
}

fn scoped(bus: &mut impl Call, id: &str, scope: &str, obj: &str, method: &str) -> bool {
    bus.call(
        "session",
        "access",
        object([
            ("ubus_rpc_session", string(id)),
            ("scope", string(scope)),
            ("object", string(obj)),
            ("function", string(method)),
        ]),
    )
    .is_ok_and(|value| value.get("access") == Some(&Json::Bool(true)))
}
