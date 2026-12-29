//! DNS configuration and records share the caller's dhcp journal. The
//! firewall package only provides optional set suggestions; it is never
//! an edit target and does not grant DNS rights.
mod edit;
mod fields;
mod help;
mod https;
mod records;
mod render;
#[cfg(test)]
mod tests;

use super::{
    Bindings, Call, Json, Page, Request, Response, Session, Status, flag, input, members, package,
    rows::Rows, string, text, values,
};
use fields::{Record, TABS};

pub const PATH: &str = "admin/network/dns";
const CONFIG: &str = "dhcp";
const KINDS: &[&str] = &[
    "dnsmasq", "domain", "srvhost", "mxhost", "cname", "dnsrr", "ipset",
];

struct Config {
    rows: Rows,
    dnssec: bool,
    no_sets: bool,
}

impl Config {
    fn read(bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        let rows = Rows::new(package(bus, s, CONFIG)?)?;
        let features = match s.invoke(bus, "luci", "getFeatures", []) {
            Ok(features) => features,
            Err(owrt_ubus::status::PERMISSION_DENIED) => Json::Null,
            Err(code) => return Err(Status::Ubus(code)),
        };
        let dns = features.get("dnsmasq");
        Ok(Self {
            rows,
            dnssec: dns.is_some_and(|f| flag(f, "dnssec")),
            no_sets: dns.is_some_and(|f| {
                ["ipset", "nftset"]
                    .iter()
                    .all(|name| f.get(name) == Some(&Json::Bool(false)))
            }),
        })
    }

    fn revision(&self) -> String {
        format!("{}:{}", u8::from(self.dnssec), self.rows.revision(KINDS))
    }

    fn instances(&self) -> impl Iterator<Item = (&str, &Json)> {
        self.rows
            .iter()
            .filter(|(_, r)| text(r, ".type") == Some("dnsmasq"))
    }
}

pub fn view(
    page: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<String, Status> {
    let config = Config::read(bus, s)?;
    let sets = if s.has(bus, "uci", "firewall", "read") {
        s.invoke(
            bus,
            "uci",
            "get",
            [("config", string("firewall")), ("type", string("ipset"))],
        )
        .ok()
    } else {
        None
    };
    let hints = s
        .invoke(bus, "luci-rpc", "getHostHints", [])
        .unwrap_or(Json::Null);
    let networks = Bindings::with_loopback(bus, s);
    let write = writable && s.has(bus, "uci", CONFIG, "write");
    Ok(render::view(
        page,
        &config,
        &s.token,
        write,
        &networks,
        sets.as_ref().and_then(|r| r.get("values")),
        &hints,
    ))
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
    let config = Config::read(bus, s)?;
    if req.posted("before") != Some(config.revision().as_str()) {
        return Err(Status::Bad);
    }
    config.plan(&command)?.stage(bus, s)?;
    Ok(Response::empty(Status::Ok))
}
