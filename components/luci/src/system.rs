//! System Properties. Keep the two UCI packages in the caller's rpcd
//! session. Rendering, validation and staging share one set of fields.
pub mod attended;
mod bindings;
pub mod dhcp;
pub mod dns;
mod files;
pub mod fw;
mod instances;
pub mod interfaces;
pub mod ipset;
pub mod leds;
pub mod mounts;
pub mod routing;
mod rows;
pub mod sections;
pub mod switch;
pub mod wireless;

pub fn file_action(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
    path: &str,
) -> Result<Response, Status> {
    let config = match path {
        ipset::PATH => "firewall",
        wireless::PATH => "wireless",
        _ => return Err(Status::Bad),
    };
    if !writable || !s.has(bus, "uci", config, "write") {
        return Err(Status::Forbidden);
    }
    files::action(req, bus, s)
}

// A document starts a new editor. A readback updates the mounted
// editor and must include the journal if the change was staged.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Delivery {
    Document,
    Readback,
}

pub enum Outcome {
    Link,
    Journal,
}
use bindings::Bindings;
pub(crate) mod check;
mod control;
mod edit;
mod patch;
mod render;
mod schema;

use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status},
    page::Page,
    session::Session,
};
use owrt_ubus::json::Json;
use schema::Form;

pub const PATH: &str = "admin/system/system";

struct Source {
    system: Json,
    luci: Json,
    features: Json,
    zones: Json,
    networks: Option<Bindings>,
    daemon: Option<bool>,
}

fn members(object: &Json) -> &[(String, Json)] {
    if let Json::Object(items) = object {
        items
    } else {
        &[]
    }
}

fn text<'a>(object: &'a Json, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Json::as_str)
}

fn values<'a>(row: &'a Json, key: &str) -> Vec<&'a str> {
    match row.get(key) {
        Some(Json::Array(v)) => v.iter().filter_map(Json::as_str).collect(),
        Some(Json::Str(s)) => s.split_whitespace().collect(),
        _ => Vec::new(),
    }
}

fn flag(object: &Json, key: &str) -> bool {
    matches!(object.get(key), Some(Json::Bool(true) | Json::Int(1)))
}

fn package(bus: &mut impl Call, s: &Session, name: &str) -> Result<Json, Status> {
    let reply = s
        .invoke(bus, "uci", "get", [("config", string(name))])
        .map_err(Status::Ubus)?;
    let Json::Object(parts) = reply else {
        return Err(Status::Unavailable);
    };
    parts
        .into_iter()
        .find_map(|(k, v)| (k == "values" && matches!(v, Json::Object(_))).then_some(v))
        .ok_or(Status::Unavailable)
}

fn input(req: &Request, name: &str) -> Result<Json, Status> {
    req.posted(name)
        .and_then(|v| owrt_ubus::json::parse_unique(v.as_bytes()).ok())
        .ok_or(Status::Bad)
}

impl Source {
    fn read(bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        let system = package(bus, s, "system")?;
        let luci = package(bus, s, "luci")?;
        // The getFeatures permission is a separate ACL. A read-only
        // system profile can lack it; do not invent optional sections.
        let features = match s.invoke(bus, "luci", "getFeatures", []) {
            Ok(v) => v,
            Err(owrt_ubus::status::PERMISSION_DENIED) => Json::Null,
            Err(code) => return Err(Status::Ubus(code)),
        };
        let zones = s
            .invoke(bus, "luci", "getTimezones", [])
            .map_err(Status::Ubus)?;
        let rc = s
            .invoke(bus, "rc", "list", [("name", string("sysntpd"))])
            .map_err(Status::Ubus)?;
        let daemon = rc.get("sysntpd").map(|item| flag(item, "enabled"));
        let networks = flag(&features, "sysntpd").then(|| Bindings::read(bus, s));
        Ok(Self {
            system,
            luci,
            features,
            zones,
            networks,
            daemon,
        })
    }
}

fn epoch(bus: &mut impl Call, s: &Session) -> Result<i64, Status> {
    match s
        .invoke(bus, "luci", "getUnixtime", [])
        .map_err(Status::Ubus)?
        .get("result")
    {
        Some(Json::Int(t)) => Ok(*t),
        _ => Err(Status::Unavailable),
    }
}

pub fn view(
    page: &Page<'_>,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<String, Status> {
    let source = Source::read(bus, s)?;
    let form = Form::new(&source)?;
    let write =
        writable && s.has(bus, "uci", "system", "write") && s.has(bus, "uci", "luci", "write");
    Ok(render::view(page, &form, epoch(bus, s)?, &s.token, write))
}

fn rc(bus: &mut impl Call, s: &Session, action: &'static str) -> Result<(), Status> {
    let reply = s
        .invoke(
            bus,
            "rc",
            "init",
            [("name", string("sysntpd")), ("action", string(action))],
        )
        .map_err(Status::Ubus)?;
    match reply.get("result") {
        Some(Json::Int(n)) if *n != 0 => Err(Status::Unavailable),
        Some(Json::Bool(false)) => Err(Status::Unavailable),
        _ => Ok(()),
    }
}

pub fn submit(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Response, Status> {
    if !writable || req.posted("token") != Some(s.token.as_str()) {
        return Err(Status::Forbidden);
    }
    match req.posted("action") {
        Some("browser") => {
            let time = req
                .posted("epoch")
                .and_then(|v| v.parse::<u32>().ok())
                .ok_or(Status::Bad)?;
            s.invoke(
                bus,
                "luci",
                "setLocaltime",
                [("localtime", Json::Int(time.into()))],
            )
            .map_err(Status::Ubus)?;
        }
        Some("ntp") => {
            let rc_list = s
                .invoke(bus, "rc", "list", [("name", string("sysntpd"))])
                .map_err(Status::Ubus)?;
            if !rc_list.get("sysntpd").is_some_and(|d| flag(d, "enabled")) {
                return Err(Status::NotFound);
            }
            rc(bus, s, "restart")?;
        }
        Some("save") => {
            if !s.has(bus, "uci", "system", "write") || !s.has(bus, "uci", "luci", "write") {
                return Err(Status::Forbidden);
            }
            let before = input(req, "before")?;
            let values = input(req, "values")?;
            // Do not race another native editor or retry ambiguous writes.
            let _guard = crate::cgi::edit_lock()?;
            let source = Source::read(bus, s)?;
            let form = Form::new(&source)?;
            let edits = edit::plan(&form, &before, &values)?;
            edits.stage(bus, s)?;
            // The caller renders the authoritative session journal on success.
        }
        _ => return Err(Status::Bad),
    }
    Ok(Response::empty(Status::Ok))
}

pub fn time(bus: &mut impl Call, s: &Session) -> Result<Response, Status> {
    Ok(Response::json(Json::Int(epoch(bus, s)?).to_bytes()))
}

/// Only for a fixed device action with server-derived argv. Both file
/// path permission and generic rpcd method permission are mandatory.
/// Never retry: loss of the reply does not imply the operation failed.
fn device_action(
    bus: &mut impl Call,
    s: &Session,
    command: &'static str,
    params: Vec<Json>,
) -> Result<(), Status> {
    if !s.has(bus, "file", command, "exec") {
        return Err(Status::Forbidden);
    }
    let data = s
        .invoke(
            bus,
            "file",
            "exec",
            [
                ("command", string(command)),
                ("params", Json::Array(params)),
            ],
        )
        .map_err(Status::Ubus)?;
    if data.get("code") == Some(&Json::Int(0)) {
        Ok(())
    } else {
        Err(Status::Unavailable)
    }
}
