//! The LED page edits session-scoped UCI state. Hardware effects belong
//! to the system service after Apply, not the web request.
mod render;
mod stage;
#[cfg(test)]
mod tests;

use super::{input, members, package, text};
use crate::{
    bus::{Call, object, string},
    cgi::{Request, Response, Status},
    page::Page,
    session::Session,
};
use owrt_ubus::json::Json;
use std::collections::BTreeSet;

pub const PATH: &str = "admin/system/leds";
const COLUMNS: [&str; 4] = ["name", "sysfs", "trigger", "interval"];
const CONDITIONAL: [&str; 6] = ["delayon", "delayoff", "default", "dev", "mode", "inverted"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Trigger {
    Timer,
    Off,
    Network,
    Heartbeat,
    On,
}

impl Trigger {
    // File enumeration order in the two reference images, not kernel order.
    const STOCK: [Self; 5] = [
        Self::Timer,
        Self::Off,
        Self::Network,
        Self::Heartbeat,
        Self::On,
    ];
    fn name(self) -> &'static str {
        match self {
            Self::Timer => "timer",
            Self::Off => "none",
            Self::Network => "netdev",
            Self::Heartbeat => "heartbeat",
            Self::On => "default-on",
        }
    }
    fn inputs(self) -> &'static [&'static str] {
        match self {
            Self::Timer => &["delayon", "delayoff"],
            Self::Off => &["default"],
            Self::Network => &["dev", "mode"],
            Self::Heartbeat => &["inverted"],
            Self::On => &[],
        }
    }
}

const MODES: [(&str, &str); 11] = [
    ("link", "Link On"),
    ("link_10", "Link 10M On"),
    ("link_100", "Link 100M On"),
    ("link_1000", "Link 1G On"),
    ("link_2500", "Link 2.5G On"),
    ("link_5000", "Link 5G On"),
    ("link_10000", "Link 10G On"),
    ("half_duplex", "Half Duplex"),
    ("full_duplex", "Full Duplex"),
    ("tx", "Transmit"),
    ("rx", "Receive"),
];

struct Lights {
    names: BTreeSet<String>,
    triggers: Vec<Trigger>,
}

impl Lights {
    fn read(bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        Self::from(s.invoke(bus, "luci", "getLEDs", []).map_err(Status::Ubus)?)
    }

    fn from(value: Json) -> Result<Self, Status> {
        let Json::Object(rows) = value else {
            return Err(Status::Unavailable);
        };
        let mut names = BTreeSet::new();
        let mut offered = BTreeSet::new();
        for (name, item) in rows {
            if matches!(name.as_str(), "" | "." | "..")
                || name.contains('/')
                || name.chars().any(char::is_control)
                || !names.insert(name)
            {
                return Err(Status::Unavailable);
            }
            let Some(values) = item.get("triggers").and_then(Json::as_array) else {
                return Err(Status::Unavailable);
            };
            for entry in values {
                offered.insert(entry.as_str().ok_or(Status::Unavailable)?.to_owned());
            }
        }
        // LuCI offers the union, not a per-device intersection. No plugin
        // file list or executable module is needed for these five forms.
        let triggers = Trigger::STOCK
            .into_iter()
            .filter(|t| offered.contains(t.name()))
            .collect();
        Ok(Self { names, triggers })
    }
}

struct Grid(super::rows::Rows);
impl Grid {
    fn new(package: Json) -> Result<Self, Status> {
        let rows = super::rows::Rows::new(package)?;
        for (_, row) in rows.iter() {
            if text(row, ".type") != Some("led") {
                continue;
            }
            for key in COLUMNS.into_iter().chain(CONDITIONAL) {
                if let Some(value) = row.get(key)
                    && value.as_str().is_none()
                    && !(key == "mode"
                        && value
                            .as_array()
                            .is_some_and(|items| items.iter().all(|v| v.as_str().is_some())))
                {
                    return Err(Status::Unavailable);
                }
            }
        }
        Ok(Self(rows))
    }
    fn leds(&self) -> impl Iterator<Item = (&str, &Json)> {
        self.0
            .iter()
            .filter(|(_, r)| text(r, ".type") == Some("led"))
    }
    fn find(&self, id: &str) -> Result<(&str, &Json), Status> {
        self.leds().find(|(k, _)| *k == id).ok_or(Status::Bad)
    }

    // Do not expose the rest of system (or unknown LED options) to Wasm.
    fn baseline(&self) -> Json {
        Json::Array(
            self.leds()
                .map(|(id, row)| {
                    let fields = COLUMNS
                        .into_iter()
                        .chain(CONDITIONAL)
                        .filter_map(|k| row.get(k).map(|v| (k.to_owned(), v.clone())))
                        .collect();
                    object([("id", string(id)), ("values", Json::Object(fields))])
                })
                .collect(),
        )
    }
}

pub fn view(
    page: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<String, Status> {
    let grid = Grid::new(package(bus, s, "system")?)?;
    let lights = Lights::read(bus, s)?;
    let write = writable && s.has(bus, "uci", "system", "write");
    let links = lights
        .triggers
        .contains(&Trigger::Network)
        .then(|| crate::overview::Network::links(bus, s));
    Ok(render::view(
        page,
        &grid,
        &lights,
        links.as_ref(),
        &s.token,
        write,
    ))
}

pub fn submit(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Response, Status> {
    req.action(&s.token, 3)?;
    if !writable || !s.has(bus, "uci", "system", "write") {
        return Err(Status::Forbidden);
    }
    let before = input(req, "before")?;
    let moves = input(req, "moves")?;
    let command = input(req, "command")?;
    let _guard = crate::cgi::edit_lock()?;
    let grid = Grid::new(package(bus, s, "system")?)?;
    if before != grid.baseline() {
        return Err(Status::Bad);
    }
    let plan = grid.plan(&command, &moves, || Lights::read(bus, s))?;
    plan.stage(bus, s)?;
    Ok(Response::empty(Status::Ok))
}
