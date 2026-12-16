//! Logical networks own references to links, firewall zones and DHCP
//! pools. Read a consistent session projection before starting an edit;
//! link operations never commit, apply, or reconstruct staged settings.
mod device_edit;
mod devices;
mod display;
mod form;
mod globals;
mod migrate;
mod packages;
mod pools;
mod profile;
mod protocol;
mod render;
mod state;
#[cfg(test)]
mod tests;
mod vlan_table;
mod vlans;
pub(super) mod zone;

use super::{
    Call, Delivery, Json, Page, Request, Response, Session, Status, flag, input, package,
    rows::Rows, text,
};
use crate::{
    bus::{object, string},
    page::escape,
};
use migrate::Migration;
use packages::{Edit, Packages};
use state::{LinkAction, Live};
use std::collections::BTreeMap;

pub const PATH: &str = "admin/network/network";

use super::Outcome;

fn multipath(bus: &mut impl Call, s: &Session) -> bool {
    s.invoke(bus, "luci", "getFeatures", [])
        .is_ok_and(|v| flag(&v, "mptcp"))
}

// Read the full dialog only on explicit open. Even authorized PPP data
// has no place in a status poll, an unrelated form, or the request URL.
pub fn inspect(
    page: &Page,
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Response, Status> {
    req.action(&s.token, 2)?;
    let command = input(req, "inspect")?;
    let [Json::Str(kind), Json::Str(id)] = command.as_array().ok_or(Status::Bad)? else {
        return Err(Status::Bad);
    };
    let cfg = Packages::read(bus, s)?;
    if req.posted("before") != Some(&cfg.revision()) {
        return Err(Status::Bad);
    }
    let can_write = writable && s.has(bus, "uci", "network", "write");
    let live = Live::read(bus, s)?;
    let modems = cfg
        .interface(id)
        .ok()
        .is_some_and(|(_, row)| text(row, "proto") == Some("ppp"));
    let available = form::Available::read(bus, s, modems);
    let ctx = form::Form {
        cfg: &cfg,
        live: &live,
        page,
        available,
        disabled: if can_write { "" } else { " disabled" },
    };
    let html = match kind.as_str() {
        "device-add" if id.is_empty() && can_write => device_edit::modal(&ctx, id, bus, s)?,
        "device-edit" if !id.is_empty() => device_edit::modal(&ctx, id, bus, s)?,
        "interface-edit" => protocol::modal(&ctx, id)?,
        "interface-add" if id.is_empty() && can_write => protocol::create_dialog(&ctx),
        _ => return Err(Status::Bad),
    };
    Ok(Response::empty(Status::Ok).body(html))
}

pub fn view(
    page: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
    counts: &BTreeMap<String, usize>,
    delivery: Delivery,
) -> Result<String, Status> {
    let cfg = Packages::read(bus, s)?;
    let can_write = writable && s.has(bus, "uci", "network", "write");
    let live = Live::read(bus, s)?;
    let body = render::View {
        page,
        live: &live,
        cfg: &cfg,
        can_write,
        counts,
        multipath: multipath(bus, s),
    };
    Ok(body.render(&s.token, delivery))
}

// No interface identifiers or input values in the URL. The original
// live=1 request includes editor summaries. A closed editor can opt out.
#[derive(Clone, Copy)]
pub enum Projection {
    Table,
    WithEditor,
}

// Poll neither reads the wireless keys nor rebuilds forms. Send only the
// changing device and status fragments; pending edits remain page-owned.
pub fn poll(
    p: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
    mode: Projection,
) -> Result<Response, Status> {
    let rows = Rows::new(package(bus, s, "network")?)?;
    let live = Live::read(bus, s)?;
    let allowed = writable && s.has(bus, "uci", "network", "write");
    let mut reports = Vec::new();
    for network in live.interfaces(&rows) {
        let (summary, info) = display::summary(p, &live, &rows, &network, 0);
        let summary = ("summary", string(summary));
        let info = ("info", string(info));
        let restart = ("restart", Json::Bool(allowed && network.state.restart()));
        let stop = ("stop", Json::Bool(allowed && network.state.stop()));
        let report = match mode {
            Projection::Table => object([summary, info, restart, stop]),
            Projection::WithEditor => {
                let modal = ("modal", string(display::modal(p, &live, &rows, &network)));
                object([summary, info, modal, restart, stop])
            }
        };
        reports.push((network.name.to_owned(), report));
    }
    Ok(Response::json(Json::Object(reports).to_bytes()))
}

fn operation<'a>(cfg: &'a Packages, action: &[Json]) -> Result<Edit<'a>, Status> {
    match action {
        [Json::Str(op)] if op == "save" => Ok(Edit::new()),
        [Json::Str(op), Json::Str(id)] if op == "interface-remove" => cfg.remove(id),
        [Json::Str(op), Json::Str(id)] if op == "device-remove" => {
            let (id, device) = cfg.network.find(id)?;
            if text(device, ".type") != Some("device") {
                return Err(Status::Bad);
            }
            let mut edit = Edit::new();
            // Remove only this bridge's child VLANs, then the owner.
            if text(device, "type") == Some("bridge")
                && let Some(name) = text(device, "name")
            {
                edit.network
                    .remove
                    .extend(vlans::entries(&cfg.network, name).map(|(id, _)| id));
            }
            edit.network.remove.push(id);
            Ok(edit)
        }
        _ => Err(Status::Bad),
    }
}

pub fn submit(
    page: &Page,
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Outcome, Status> {
    if !writable || !s.has(bus, "uci", "network", "write") {
        return Err(Status::Forbidden);
    }
    req.action(&s.token, 2)?;
    let command = input(req, "command")?;
    let _guard = crate::cgi::edit_lock()?;
    let cfg = Packages::read(bus, s)?;
    if req.posted("before") != Some(&cfg.revision()) {
        return Err(Status::Bad);
    }
    let parts = command.as_array().ok_or(Status::Bad)?;
    if let Some(migration) = Migration::required(&cfg.network) {
        if !matches!(parts,[Json::Str(op)] if op=="migrate") {
            return Err(Status::Bad);
        }
        migration.plan(&cfg.network)?.stage(bus, s)?;
        return Ok(Outcome::Journal);
    }
    if let [Json::Str(action), Json::Str(id)] = parts {
        let link = match action.as_str() {
            "restart" => LinkAction::Restart,
            "stop" => LinkAction::Stop,
            _ => return Err(Status::Bad),
        };
        link.invoke(bus, s, &cfg, id)?;
        return Ok(Outcome::Link);
    }
    if let [Json::Str(op), Json::Str(id), data] = parts {
        let live = Live::read(bus, s)?;
        let available = form::Available::read(bus, s, false);
        let context = form::Form {
            cfg: &cfg,
            live: &live,
            page,
            available,
            disabled: "",
        };
        let edit = match op.as_str() {
            "interface" | "pool" => protocol::plan(&context, id, data, op == "pool")?,
            "device" => device_edit::plan(&context, id, data, bus, s)?,
            "new" if id == "_new_" => protocol::create(&context, data)?,
            _ => return Err(Status::Bad),
        };
        edit.stage(bus, s)?;
        return Ok(Outcome::Journal);
    }
    let [Json::Array(action), globals] = parts else {
        return Err(Status::Bad);
    };
    let mut edit = operation(&cfg, action)?;
    globals::apply(&cfg.network, globals, multipath(bus, s), &mut edit.network)?;
    edit.stage(bus, s)?;
    Ok(Outcome::Journal)
}
