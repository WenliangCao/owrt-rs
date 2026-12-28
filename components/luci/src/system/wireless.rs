//! Radio administration. Configuration is owned by this rpcd session.
//! Runtime updates are strictly an output projection. Never put credentials,
//! raw ubus objects or editable wireless rows into the refresh feed.
mod config;
mod display;
mod editor;
mod frequency;
mod options;
pub(crate) mod overview;
mod render;
mod scan;
mod state;
mod stations;
mod summary;

use super::{
    Call, Json, Outcome, Page, Request, Response, Session, Status, device_action, flag, input,
    package, rows::Rows, string, text,
};
use crate::{
    bus::{Bus, object},
    page::escape,
};
use config::Config;
use state::State;
use std::collections::BTreeMap;

pub const PATH: &str = "admin/network/wireless";

fn writable(bus: &mut impl Call, s: &Session, route: bool) -> bool {
    route && s.has(bus, "uci", "wireless", "write")
}

pub fn view(
    p: &Page,
    bus: &mut Bus,
    s: &Session,
    route: bool,
    counts: &BTreeMap<String, usize>,
) -> Result<String, Status> {
    let cfg = Config::read(bus, s)?;
    let write = writable(bus, s, route);
    let view = render::View {
        page: p,
        cfg: &cfg,
        token: &s.token,
        write,
        counts,
    };
    if cfg.needs_migration() {
        return Ok(view.render(&[], "", ""));
    }
    let state = State::read(bus, s);
    let radios = state.radios(&cfg.wifi);
    let (table, summary) = stations::table(p, bus, s, &radios, &cfg.firewall, write);
    Ok(view.render(&radios, &table, &summary))
}

pub fn poll(p: &Page, bus: &mut Bus, s: &Session, route: bool) -> Result<Response, Status> {
    let wifi = Rows::new(package(bus, s, "wireless")?)?;
    let fw = Rows::new(package(bus, s, "firewall")?)?;
    let state = State::read(bus, s);
    let radios = state.radios(&wifi);
    let write = writable(bus, s, route);
    let (table, summary) = stations::table(p, bus, s, &radios, &fw, write);
    let mut sections = vec![];
    for radio in &radios {
        let (badge, info) = display::radio(p, radio);
        sections.push((
            radio.id.to_string(),
            object([("badge", string(badge)), ("info", string(info))]),
        ));
        for net in &radio.nets {
            let (badge, info) = display::network(p, net, 0);
            let dialog = display::modal(p, net);
            sections.push((
                net.id.to_string(),
                object([
                    ("badge", string(badge)),
                    ("info", string(info)),
                    ("dialog", string(dialog)),
                ]),
            ));
        }
    }
    Ok(Response::json(
        object([
            ("rows", Json::Object(sections)),
            ("table", string(table)),
            ("summary", string(summary)),
        ])
        .to_bytes(),
    ))
}

fn snapshot(bus: &mut Bus, s: &Session, req: &Request) -> Result<Config, Status> {
    let cfg = Config::read(bus, s)?;
    if req.posted("before") != Some(&cfg.revision()) {
        return Err(Status::Bad);
    }
    Ok(cfg)
}

pub fn inspect(
    p: &Page,
    req: &Request,
    bus: &mut Bus,
    s: &Session,
    route: bool,
) -> Result<Response, Status> {
    req.action(&s.token, 2)?;
    let inspect = input(req, "inspect")?;
    let cfg = snapshot(bus, s, req)?;
    if cfg.needs_migration() {
        return Err(Status::Bad);
    }
    let write = writable(bus, s, route);
    let kind = inspect.as_array().ok_or(Status::Bad)?;
    let html = match kind {
        [Json::Str(op), Json::Str(id)] if op == "edit" || op == "add" && write => {
            editor::dialog(p, bus, s, &cfg, id, op == "add", write)?
        }
        [Json::Str(op), Json::Str(id)] if op == "scan" && write => {
            let (device, _) = cfg.device(id)?;
            return scan::results(p, bus, s, device);
        }
        [Json::Str(op), Json::Str(id), bss] if op == "join" && write => {
            scan::dialog(p, bus, s, &cfg, id, bss)?
        }
        _ => return Err(Status::Bad),
    };
    Ok(Response::empty(Status::Ok).body(html))
}

pub fn submit(
    p: &Page,
    req: &Request,
    bus: &mut Bus,
    s: &Session,
    route: bool,
) -> Result<Outcome, Status> {
    if !writable(bus, s, route) {
        return Err(Status::Forbidden);
    }
    req.action(&s.token, 2)?;
    let command = input(req, "command")?;
    let parts = command.as_array().ok_or(Status::Bad)?;
    let _guard = crate::cgi::edit_lock()?;
    let cfg = snapshot(bus, s, req)?;
    if cfg.needs_migration() {
        if !matches!(parts,[Json::Str(op)] if op=="migrate") {
            return Err(Status::Bad);
        }
        cfg.migrate(bus, s)?;
        return Ok(Outcome::Journal);
    }
    let edit = match parts {
        [Json::Str(op)] if op == "save" => return Ok(Outcome::Journal),
        [Json::Str(op), Json::Str(id)] if op == "restart" => {
            let (id, _) = cfg.device(id)?;
            device_action(bus, s, "/sbin/wifi", vec![string("up"), string(id)])?;
            return Ok(Outcome::Link);
        }
        [Json::Str(op), Json::Str(id), Json::Str(mac)] if op == "disconnect" => {
            cfg.interface(id)?;
            let state = State::read(bus, s);
            let radios = state.radios(&cfg.wifi);
            let net = radios
                .iter()
                .flat_map(|r| &r.nets)
                .find(|n| n.id == id)
                .ok_or(Status::Bad)?;
            stations::disconnect(bus, s, net, mac)?;
            return Ok(Outcome::Link);
        }
        [Json::Str(op), Json::Str(id)] if op == "toggle" => cfg.toggle(id)?,
        [Json::Str(op), Json::Str(id)] if op == "remove" => cfg.remove(id)?,
        [Json::Str(op), Json::Str(id), values] => editor::plan(p, bus, s, &cfg, id, values, op)?,
        [Json::Str(op), Json::Str(id), bss, values] if op == "join" => {
            scan::plan(bus, s, &cfg, id, bss, values)?
        }
        _ => return Err(Status::Bad),
    };
    edit.stage(bus, s)?;
    Ok(Outcome::Journal)
}
