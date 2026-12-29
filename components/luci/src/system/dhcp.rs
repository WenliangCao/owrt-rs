//! DHCP configuration is one journal, not a second copy of the DNS page.
//! Static leases are independent of the installed server implementations.
//! Polling may read active leases but cannot replace the configuration.
mod edit;
mod fields;
mod help;
mod render;
mod tables;
#[cfg(test)]
mod tests;

use super::{
    Bindings, Call, Json, Page, Request, Response, Session, Status, input, members, package,
    rows::Rows, string, text, values,
};
use crate::overview::fetch;
use fields::Grid;

pub const PATH: &str = "admin/network/dhcp";
const CONFIG: &str = "dhcp";
const KINDS: &[&str] = &[
    "dnsmasq",
    "odhcpd",
    "dhcp",
    "host",
    "relay",
    "tag",
    "match",
    "vendorclass",
    "userclass",
    "boot",
    "boot6",
];

fn enabled(features: &Json, key: &str) -> bool {
    matches!(features.get(key), Some(Json::Object(_) | Json::Bool(true)))
}

struct Config {
    rows: Rows,
    dnsmasq: bool,
    odhcpd: bool,
    no_odhcpd_v4: bool,
}

impl Config {
    fn read(bus: &mut impl Call, s: &Session) -> Result<(Self, Json), Status> {
        let rows = Rows::new(package(bus, s, CONFIG)?)?;
        let features = s
            .invoke(bus, "luci", "getFeatures", [])
            .map_err(Status::Ubus)?;
        let dnsmasq = enabled(&features, "dnsmasq");
        let odhcpd = enabled(&features, "odhcpd");
        let no_odhcpd_v4 =
            features.get("odhcpd").and_then(|d| d.get("dhcpv4")) == Some(&Json::Bool(false));
        Ok((
            Self {
                rows,
                dnsmasq,
                odhcpd,
                no_odhcpd_v4,
            },
            features,
        ))
    }
    fn revision(&self) -> String {
        format!(
            "{}{}{}:{}",
            u8::from(self.dnsmasq),
            u8::from(self.odhcpd),
            u8::from(self.no_odhcpd_v4),
            self.rows.revision(KINDS)
        )
    }
    fn can_set_main_dhcp(&self, row: &Json) -> bool {
        // An already enabled, unsupported setting must still be removable.
        !self.no_odhcpd_v4 || text(row, "maindhcp") == Some("1")
    }
    fn sections(&self, kind: &'static str) -> impl Iterator<Item = (&str, &Json)> {
        self.rows
            .iter()
            .filter(move |(_, row)| text(row, ".type") == Some(kind))
    }
    fn visible(&self, kind: Grid) -> bool {
        match kind {
            Grid::Host => true,
            Grid::Boot6 => self.odhcpd && self.sections("odhcpd").next().is_some(),
            _ => self.dnsmasq && self.sections("dnsmasq").next().is_some(),
        }
    }
}

// The only context needed to validate a newly selected address or tag
// is the live network inventory and names, never service commands.
#[derive(Default)]
struct Context {
    pools: Vec<(String, u8)>,
    addresses: Vec<String>,
    names: Vec<String>,
}

impl Context {
    fn read(c: &Config, net: &Bindings, bus: &mut impl Call, s: &Session) -> Self {
        let mut pools = Vec::new();
        for (_, row) in c.sections("dhcp") {
            if text(row, "ignore") == Some("1") {
                continue;
            }
            let Some((ip, prefix)) =
                text(row, "interface").and_then(|name| net.links.first_ipv4(name))
            else {
                continue;
            };
            pools.push((ip.to_owned(), prefix));
        }
        let mut names: Vec<_> = net.links.device_names().map(str::to_owned).collect();
        if c.dnsmasq {
            names.extend(
                members(&fetch(bus, s, "service", "list"))
                    .iter()
                    .map(|(k, _)| k.clone()),
            );
        }
        let addresses = net
            .addresses()
            .into_iter()
            .map(|(ip, _)| ip.to_owned())
            .collect();
        Self {
            pools,
            addresses,
            names,
        }
    }
}

pub fn view(
    page: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<String, Status> {
    let (config, features) = Config::read(bus, s)?;
    let net = Bindings::with_loopback(bus, s);
    let ctx = Context::read(&config, &net, bus, s);
    let hints = render::Hints {
        hosts: fetch(bus, s, "luci-rpc", "getHostHints"),
        duids: fetch(bus, s, "luci-rpc", "getDUIDHints"),
        vendors: if enabled(&features, "ufpd") {
            fetch(bus, s, "fingerprint", "fingerprint")
        } else {
            Json::Null
        },
        features,
    };
    let disabled = if writable && s.has(bus, "uci", CONFIG, "write") {
        ""
    } else {
        " disabled"
    };
    let view = super::instances::View {
        page,
        networks: &net,
        disabled,
    };
    Ok(render::view(&view, &config, &ctx, &hints, &s.token))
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
    let (config, _) = Config::read(bus, s)?;
    if req.posted("before") != Some(config.revision().as_str()) {
        return Err(Status::Bad);
    }
    let net = Bindings::with_loopback(bus, s);
    let ctx = Context::read(&config, &net, bus, s);
    config.plan(&command, &ctx)?.stage(bus, s)?;
    Ok(Response::empty(Status::Ok))
}

pub fn leases(bus: &mut impl Call, s: &Session) -> Result<Response, Status> {
    let Json::Object(mut reply) = s
        .invoke(bus, "luci-rpc", "getDHCPLeases", [])
        .map_err(Status::Ubus)?
    else {
        return Err(Status::Unavailable);
    };
    reply.retain(|(key, _)| matches!(key.as_str(), "dhcp_leases" | "dhcp6_leases"));
    Ok(Response::json(Json::Object(reply).to_bytes()))
}
