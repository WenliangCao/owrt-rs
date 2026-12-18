//! Four routing grids edit a single ordered UCI package, never kernel
//! state. The snapshot owns all section IDs; the browser only sees the
//! typed projection needed by the editor and an opaque revision.
mod render;
mod stage;
#[cfg(test)]
mod tests;
use super::{Bindings, input, members, package, rows::Rows, text};
use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status},
    page::Page,
    session::Session,
};
use owrt_ubus::json::Json;
use std::net::Ipv6Addr;

pub const PATH: &str = "admin/network/routes";
const CONFIG: &str = "network";
const TABLES: &str = "/etc/iproute2/rt_tables";

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Kind {
    Route,
    Route6,
    Rule,
    Rule6,
}
impl Kind {
    const ALL: [Self; 4] = [Self::Route, Self::Route6, Self::Rule, Self::Rule6];
    fn parse(name: &str) -> Result<Self, Status> {
        Self::ALL
            .into_iter()
            .find(|k| k.name() == name)
            .ok_or(Status::Bad)
    }
    fn name(self) -> &'static str {
        match self {
            Self::Route => "route",
            Self::Route6 => "route6",
            Self::Rule => "rule",
            Self::Rule6 => "rule6",
        }
    }
    fn v6(self) -> bool {
        matches!(self, Self::Route6 | Self::Rule6)
    }
    fn route(self) -> bool {
        matches!(self, Self::Route | Self::Route6)
    }
    fn general(self) -> &'static [&'static str] {
        if self.route() {
            &["interface", "type", "target", "gateway"]
        } else {
            &["priority", "action", "in", "src", "ipproto", "out", "dest"]
        }
    }
    fn advanced(self) -> &'static [&'static str] {
        if self.route() {
            &["metric", "mtu", "table", "source", "onlink"]
        } else {
            &[
                "lookup",
                "goto",
                "mark",
                "sport",
                "dport",
                "tos",
                "uidrange",
                "suppress_prefixlength",
                "invert",
            ]
        }
    }
    fn fields(self) -> impl Iterator<Item = &'static str> {
        self.general().iter().chain(self.advanced()).copied()
    }
    fn actions(self) -> &'static [&'static str] {
        if self.route() {
            &[
                "local",
                "broadcast",
                "multicast",
                "unreachable",
                "prohibit",
                "blackhole",
                "anycast",
                "throw",
            ]
        } else {
            &["unreachable", "prohibit", "blackhole", "throw"]
        }
    }
}

// Preserve the old target/netmask pair unless the displayed CIDR changes.
// A malformed legacy mask must not become a host route behind the user's back.
fn target(row: &Json, v6: bool) -> String {
    let addr = text(row, "target").unwrap_or_default();
    if addr.is_empty() || addr.contains('/') {
        return addr.to_owned();
    }
    let bits = match text(row, "netmask") {
        None | Some("") => Some(if v6 { 128 } else { 32 }),
        Some(mask) if v6 => mask
            .parse::<Ipv6Addr>()
            .ok()
            .map(u128::from)
            .filter(|m| m.leading_ones() + m.trailing_zeros() == 128)
            .map(u128::leading_ones),
        Some(mask) => super::check::ipv4(mask)
            .map(u32::from_be_bytes)
            .filter(|m| m.leading_ones() + m.trailing_zeros() == 32)
            .map(u32::leading_ones),
    };
    match bits {
        Some(n) => format!("{addr}/{n}"),
        None => format!("{addr}/null"),
    }
}

struct Config {
    rows: Rows,
    revision: String,
}
impl Config {
    fn new(package: Json) -> Result<Self, Status> {
        let rows = Rows::new(package)?;
        let revision = rows.revision(&Kind::ALL.map(Kind::name));
        for (_, row) in rows.iter() {
            // Include the order of unrelated sections, not their contents.
            let ty = text(row, ".type").ok_or(Status::Unavailable)?;
            if let Ok(kind) = Kind::parse(ty) {
                for key in kind.fields().chain(["disabled", "netmask"]) {
                    if row.get(key).is_some_and(|x| x.as_str().is_none()) {
                        return Err(Status::Unavailable);
                    }
                }
            }
        }
        Ok(Self { rows, revision })
    }
    fn entries(&self) -> impl Iterator<Item = (&str, Kind, &Json)> {
        self.rows
            .iter()
            .filter_map(|(id, row)| Some((id, Kind::parse(text(row, ".type")?).ok()?, row)))
    }
    fn values(&self) -> Json {
        Json::Object(
            self.entries()
                .map(|(id, kind, row)| {
                    let values = kind
                        .fields()
                        .filter_map(|k| {
                            let v = if k == "target" {
                                string(target(row, kind.v6()))
                            } else {
                                row.get(k)?.clone()
                            };
                            Some((k.to_owned(), v))
                        })
                        .collect();
                    (id.to_owned(), Json::Object(values))
                })
                .collect(),
        )
    }
    fn read(bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        Self::new(package(bus, s, CONFIG)?)
    }
}

fn table_file(bus: &mut impl Call, s: &Session) -> Option<Json> {
    if s.has(bus, "file", TABLES, "read") {
        s.invoke(bus, "file", "read", [("path", string(TABLES))])
            .ok()
    } else {
        None
    }
}

pub(super) fn table_names(bus: &mut impl Call, s: &Session) -> Vec<(String, u32)> {
    let file = table_file(bus, s);
    let data = file
        .as_ref()
        .and_then(|j| text(j, "data"))
        .unwrap_or_default();
    render::aliases(data)
        .map(|(name, id)| (name.to_string(), id))
        .collect()
}

pub fn view(p: &Page, bus: &mut impl Call, s: &Session, writable: bool) -> Result<String, Status> {
    let cfg = Config::read(bus, s)?;
    let nets = Bindings::routing(bus, s, &cfg.rows);
    let tables = table_file(bus, s);
    let aliases = tables
        .as_ref()
        .and_then(|j| text(j, "data"))
        .unwrap_or_default();
    let write = writable && s.has(bus, "uci", CONFIG, "write");
    Ok(render::view(p, &cfg, &nets, aliases, &s.token, write))
}

pub fn submit(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Response, Status> {
    req.action(&s.token, 2)?;
    if !writable || !s.has(bus, "uci", CONFIG, "write") {
        return Err(Status::Forbidden);
    }
    let command = input(req, "command")?;
    let _guard = crate::cgi::edit_lock()?;
    let cfg = Config::read(bus, s)?;
    if req.posted("before") != Some(cfg.revision.as_str()) {
        return Err(Status::Bad);
    }
    let mut nets = None;
    cfg.plan(&command, |name| {
        nets.get_or_insert_with(|| Bindings::routing(bus, s, &cfg.rows))
            .bindings()
            .any(|(n, _)| n == name)
    })?
    .stage(bus, s)?;
    Ok(Response::empty(Status::Ok))
}
