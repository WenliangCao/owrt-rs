//! The installed firewall4 grid. A file upload changes a file, not the
//! session journal: the two operations have independent authorizations.
mod render;
#[cfg(test)]
mod tests;

use super::{
    check::ipset::invalid,
    files, input, members, package,
    patch::Delta,
    rows::{Flag, Rows},
    text,
};
use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status, edit_lock},
    page::Page,
    session::Session,
};
use owrt_ubus::json::Json;
use std::collections::BTreeSet;

pub const PATH: &str = "admin/network/firewall/ipsets";
const CONFIG: &str = "firewall";
const KINDS: &[&str] = &["ipset"];
const FIELDS: [&str; 9] = [
    "name", "comment", "family", "match", "entry", "maxelem", "loadfile", "timeout", "counters",
];

fn entries(rows: &Rows) -> impl Iterator<Item = (&str, &Json)> {
    rows.iter()
        .filter(|(_, r)| text(r, ".type") == Some("ipset"))
}

fn list(value: &Json) -> Result<Json, Status> {
    match value {
        Json::Str(s) => Ok(Json::Array(s.split_whitespace().map(string).collect())),
        Json::Array(v) if v.iter().all(|i| i.as_str().is_some()) => Ok(value.clone()),
        _ => Err(Status::Unavailable),
    }
}

fn projection(rows: &Rows, mut size: impl FnMut(&str) -> Option<i64>) -> Result<Json, Status> {
    let mut values = Vec::new();
    for (id, row) in entries(rows) {
        let mut fields = Vec::new();
        for key in FIELDS {
            let Some(v) = row.get(key) else { continue };
            let value = if matches!(key, "match" | "entry") {
                list(v)?
            } else {
                let s = v.as_str().ok_or(Status::Unavailable)?;
                if key == "loadfile"
                    && let Some(n) = size(s)
                {
                    fields.push(("bytes".to_owned(), Json::Int(n)));
                }
                string(s)
            };
            fields.push((key.to_owned(), value));
        }
        values.push((id.to_owned(), Json::Object(fields)));
    }
    Ok(Json::Object(values))
}

fn detail(
    row: &Json,
    values: &Json,
    mut select: impl FnMut(&str) -> Result<(), Status>,
) -> Result<Delta, Status> {
    if members(values).len() != FIELDS.len() {
        return Err(Status::Bad);
    }
    let mut delta = Delta::default();
    for key in FIELDS {
        let old = row.get(key);
        let value = values.get(key).ok_or(Status::Bad)?;
        let new = if matches!(key, "match" | "entry") {
            let list = value.as_array().ok_or(Status::Bad)?;
            if key == "match" && list.is_empty() {
                return Err(Status::Bad);
            }
            let mut seen = BTreeSet::new();
            for entry in list {
                let raw = entry.as_str().ok_or(Status::Bad)?;
                if raw.trim().is_empty()
                    || raw.chars().any(char::is_control)
                    || invalid(key, raw).is_some()
                    || !seen.insert(raw)
                {
                    return Err(Status::Bad);
                }
            }
            (!list.is_empty()).then(|| value.clone())
        } else {
            let raw = value.as_str().ok_or(Status::Bad)?;
            if raw.chars().any(char::is_control) || invalid(key, raw).is_some() {
                return Err(Status::Bad);
            }
            match key {
                "family" if !matches!(raw, "any" | "ipv4" | "ipv6") => return Err(Status::Bad),
                "counters" => match raw {
                    "0" => {
                        delta.change(key, old, None);
                        continue;
                    }
                    "1" => (),
                    _ => return Err(Status::Bad),
                },
                "loadfile" if !raw.is_empty() && Some(value) != old => select(raw)?,
                _ => (),
            }
            (!raw.is_empty()).then(|| value.clone())
        };
        delta.change(key, old, new);
    }
    Ok(delta)
}

pub fn view(p: &Page, bus: &mut impl Call, s: &Session, writable: bool) -> Result<String, Status> {
    let rows = Rows::new(package(bus, s, CONFIG)?)?;
    let values = projection(&rows, |path| files::size(bus, s, path))?;
    let write = writable && s.has(bus, "uci", CONFIG, "write");
    Ok(render::view(p, &rows, &values, &s.token, write))
}

pub fn file_action(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Response, Status> {
    if !writable || !s.has(bus, "uci", CONFIG, "write") {
        return Err(Status::Forbidden);
    }
    files::action(req, bus, s)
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
    let _guard = edit_lock()?;
    let rows = Rows::new(package(bus, s, CONFIG)?)?;
    if req.posted("before") != Some(rows.revision(KINDS).as_str()) {
        return Err(Status::Bad);
    }
    rows.plan(CONFIG, KINDS, Flag::Enabled, &command, |_, row, v| {
        detail(row, v, |path| files::select(bus, s, path))
    })?
    .stage(bus, s)?;
    Ok(Response::empty(Status::Ok))
}
