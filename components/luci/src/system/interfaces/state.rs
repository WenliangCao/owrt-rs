//! The configured interface and its running incarnation can disagree. A
//! pending deletion, a dynamically assigned network, and a stopped interface
//! have different valid actions even when all three have no L3 device.
use super::super::{flag, values};
use super::{Packages, Rows, text};
use crate::{
    bus::{Call, string},
    cgi::Status,
    overview::{Network, natural},
    session::Session,
};
use owrt_ubus::json::Json;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Protocol {
    Dhcp,
    Dhcp6,
    None,
    Ppp,
    Pppoe,
    Static,
}

impl Protocol {
    pub const ALL: [Self; 6] = [
        Self::Dhcp,
        Self::Dhcp6,
        Self::None,
        Self::Ppp,
        Self::Pppoe,
        Self::Static,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Dhcp => "dhcp",
            Self::Dhcp6 => "dhcpv6",
            Self::None => "none",
            Self::Ppp => "ppp",
            Self::Pppoe => "pppoe",
            Self::Static => "static",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Dhcp => "DHCP client",
            Self::Dhcp6 => "DHCPv6 client",
            Self::None => "Unmanaged",
            Self::Ppp => "PPP",
            Self::Pppoe => "PPPoE",
            Self::Static => "Static address",
        }
    }
    pub fn ppp(self) -> bool {
        matches!(self, Self::Ppp | Self::Pppoe)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum State {
    Removed,
    Dynamic,
    Starting,
    Up,
    Down,
}

impl State {
    fn of(row: Option<&Json>, status: &Json) -> Self {
        if flag(status, "dynamic") {
            Self::Dynamic
        } else if row.is_none() {
            Self::Removed
        } else if flag(status, "pending") {
            Self::Starting
        } else if flag(status, "up") {
            Self::Up
        } else {
            Self::Down
        }
    }
    pub fn editable(self) -> bool {
        !matches!(self, Self::Removed | Self::Dynamic)
    }
    pub fn restart(self) -> bool {
        matches!(self, Self::Down | Self::Up)
    }
    pub fn stop(self) -> bool {
        matches!(self, Self::Up | Self::Starting)
    }
}

pub(super) struct Interface<'a> {
    pub name: &'a str,
    pub row: &'a Json,
    pub status: &'a Json,
    pub proto: Option<Protocol>,
    pub state: State,
}
impl Interface<'_> {
    pub fn alias(&self) -> Option<&str> {
        values(self.row, "device")
            .last()
            .and_then(|name| name.strip_prefix('@'))
            .filter(|s| !s.is_empty())
    }

    pub fn device(&self) -> Option<String> {
        if let Some(name) = text(self.status, "l3_device").filter(|name| !name.is_empty()) {
            return Some(name.to_owned());
        }
        if self.proto == Some(Protocol::Ppp) {
            return Some(format!("ppp-{}", self.name));
        }
        if text(self.row, "type") == Some("bridge") {
            return Some(format!("br-{}", self.name));
        }
        let name = values(self.row, "device")
            .first()?
            .split([':', '/'])
            .next()?;
        (!name.is_empty()).then(|| name.to_owned())
    }
}

pub(super) struct Live {
    pub links: Network,
    handlers: Json,
}

impl Live {
    pub fn read(bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        let handlers = s
            .invoke(bus, "network", "get_proto_handlers", [])
            .map_err(Status::Ubus)?;
        Ok(Self {
            links: Network::links(bus, s),
            handlers,
        })
    }

    pub fn protocols(&self) -> impl Iterator<Item = Protocol> {
        Protocol::ALL
            .into_iter()
            .filter(|p| *p == Protocol::None || self.handlers.get(p.name()).is_some())
    }

    pub fn protocol(&self, name: &str) -> Option<Protocol> {
        self.protocols().find(|p| p.name() == name)
    }

    pub fn interfaces<'a>(&'a self, network: &'a Rows) -> Vec<Interface<'a>> {
        let mut joined = BTreeMap::<&str, (Option<&Json>, &Json)>::new();
        for (id, row) in network
            .iter()
            .filter(|(_, row)| text(row, ".type") == Some("interface"))
        {
            joined.insert(id, (Some(row), &Json::Null));
        }
        for (name, status) in self.links.states() {
            joined.entry(name).or_insert((None, &Json::Null)).1 = status;
        }
        joined.remove("loopback");
        let mut rows: Vec<_> = joined
            .into_iter()
            .map(|(name, (row, status))| {
                let proto = text(row.unwrap_or(status), "proto")
                    .filter(|p| !p.is_empty())
                    .unwrap_or("none");
                Interface {
                    name,
                    proto: self.protocol(proto),
                    state: State::of(row, status),
                    row: row.unwrap_or(&Json::Null),
                    status,
                }
            })
            .collect();
        rows.sort_by(|a, b| natural(a.name, b.name));
        rows
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LinkAction {
    Restart,
    Stop,
}

impl LinkAction {
    fn command(self) -> &'static str {
        match self {
            Self::Restart => "/sbin/ifup",
            Self::Stop => "/sbin/ifdown",
        }
    }
    pub fn invoke(
        self,
        bus: &mut impl Call,
        s: &Session,
        packages: &Packages,
        name: &str,
    ) -> Result<(), Status> {
        // Take only a configured interface identifier, never argv from HTTP.
        // Even the legacy command-line selector -a cannot be a UCI name.
        let (id, row) = packages.interface(name)?;
        // Display tolerates missing runtime rows. Execution must not infer
        // Down from a failed read, a just-deleted, or a dynamic interface.
        let dump = s
            .invoke(bus, "network.interface", "dump", [])
            .map_err(Status::Ubus)?;
        let runtime = dump
            .get("interface")
            .and_then(Json::as_array)
            .ok_or(Status::Unavailable)?
            .iter()
            .find(|v| text(v, "interface") == Some(id))
            .ok_or(Status::Bad)?;
        let state = State::of(Some(row), runtime);
        if !match self {
            Self::Restart => state.restart(),
            Self::Stop => state.stop(),
        } {
            return Err(Status::Bad);
        }
        // No retries: a lost reply is ambiguous.
        let command = self.command();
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
                    ("params", Json::Array(vec![string(id)])),
                ],
            )
            .map_err(Status::Ubus)?;
        if data.get("code") == Some(&Json::Int(0)) {
            Ok(())
        } else {
            Err(Status::Unavailable)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn stopping_a_start_is_not_the_same_as_starting_a_stopped_network() {
        let row = Some(&Json::Null);
        for (cfg, raw, want, restart, stop) in [
            (None, r#"{"up":true}"#, State::Removed, false, false),
            (
                None,
                r#"{"dynamic":true,"pending":true}"#,
                State::Dynamic,
                false,
                false,
            ),
            (
                row,
                r#"{"up":true,"dynamic":true}"#,
                State::Dynamic,
                false,
                false,
            ),
            (
                row,
                r#"{"up":false,"pending":true}"#,
                State::Starting,
                false,
                true,
            ),
            (row, r#"{"up":true}"#, State::Up, true, true),
            (row, r#"{}"#, State::Down, true, false),
        ] {
            let got = State::of(cfg, &parse(raw).unwrap());
            assert_eq!((got, got.restart(), got.stop()), (want, restart, stop));
        }
    }
}
