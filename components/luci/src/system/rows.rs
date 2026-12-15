//! UCI orders a package, not just the visible table. Validate identities
//! once, then replay relative moves only between members of the same grid.
use super::{patch::Target, text};
use crate::{
    bus::{Call, string},
    cgi::Status,
    session::Session,
};
use owrt_ubus::json::Json;
use std::collections::BTreeSet;

fn identifier(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub(super) struct Rows {
    sections: Vec<(String, Json)>,
}

impl Rows {
    pub(super) fn new(package: Json) -> Result<Self, Status> {
        let Json::Object(mut sections) = package else {
            return Err(Status::Unavailable);
        };
        let mut indices = BTreeSet::new();
        for (id, row) in &sections {
            if !identifier(id) || text(row, ".name") != Some(id) || text(row, ".type").is_none() {
                return Err(Status::Unavailable);
            }
            match row.get(".index") {
                Some(Json::Int(n)) if *n >= 0 && indices.insert(*n) => {}
                _ => return Err(Status::Unavailable),
            }
        }
        sections.sort_unstable_by_key(|(_, row)| match row.get(".index") {
            Some(Json::Int(n)) => *n,
            _ => 0,
        });
        Ok(Self { sections })
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&str, &Json)> {
        self.sections.iter().map(|(k, v)| (k.as_str(), v))
    }
    pub(super) fn find(&self, id: &str) -> Result<(&str, &Json), Status> {
        self.iter().find(|(k, _)| *k == id).ok_or(Status::Bad)
    }
    pub(super) fn reorder(&self, moves: &Json, allowed: &[&str]) -> Result<Vec<&str>, Status> {
        let steps = moves.as_array().ok_or(Status::Bad)?;
        if steps.is_empty() {
            return Ok(vec![]);
        }
        let mut order: Vec<_> = self.sections.iter().map(|(id, _)| id.as_str()).collect();
        for step in steps {
            let [Json::Str(from), Json::Str(to), Json::Bool(after)] =
                step.as_array().ok_or(Status::Bad)?
            else {
                return Err(Status::Bad);
            };
            if from == to {
                return Err(Status::Bad);
            }
            let (from, a) = self.find(from)?;
            let (to, b) = self.find(to)?;
            let kind = text(a, ".type").ok_or(Status::Bad)?;
            if !allowed.contains(&kind) || text(b, ".type") != Some(kind) {
                return Err(Status::Bad);
            }
            let pos = order.iter().position(|id| *id == from).ok_or(Status::Bad)?;
            order.remove(pos);
            let pos = order.iter().position(|id| *id == to).ok_or(Status::Bad)?;
            order.insert(pos + usize::from(*after), from);
        }
        if order
            .iter()
            .copied()
            .eq(self.sections.iter().map(|(id, _)| id.as_str()))
        {
            order.clear();
        }
        Ok(order)
    }
}

pub(super) struct Addition<'a> {
    pub kind: &'static str,
    pub values: Json,
    pub after: Option<&'a str>,
}

// Validate the whole request before entering this RPC boundary. A later
// provider failure may leave a partial session journal; never apply here.
pub(super) struct Journal<'a> {
    config: &'static str,
    pub remove: Option<&'a str>,
    pub add: Vec<Addition<'a>>,
    pub updates: Vec<Target<'a>>,
    order: Vec<&'a str>,
}

impl<'a> Journal<'a> {
    pub(super) fn new(config: &'static str, order: Vec<&'a str>) -> Self {
        Self {
            config,
            remove: None,
            add: Vec::new(),
            updates: Vec::new(),
            order,
        }
    }
    pub(super) fn append(&mut self, kind: &'static str, values: Json) {
        self.add.push(Addition {
            kind,
            values,
            after: None,
        });
    }
    pub(super) fn insert_after(
        &mut self,
        rows: &'a Rows,
        source: &'a str,
        kind: &'static str,
        values: Json,
    ) {
        if self.order.is_empty() {
            self.order = rows.iter().map(|(id, _)| id).collect()
        }
        self.add.push(Addition {
            kind,
            values,
            after: Some(source),
        });
    }

    pub(super) fn stage(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        let Self {
            config,
            remove,
            add,
            mut updates,
            order,
        } = self;
        if add
            .iter()
            .filter_map(|item| item.after)
            .any(|source| remove == Some(source) || !order.contains(&source))
        {
            return Err(Status::Bad);
        }
        let delete = remove.is_some() || updates.iter().any(|t| !t.delta.remove.is_empty());
        let set = updates.iter().any(|t| !t.delta.set.is_empty());
        for (needed, method) in [
            (delete, "delete"),
            (!add.is_empty(), "add"),
            (set, "set"),
            (!order.is_empty(), "order"),
        ] {
            if needed && !s.permits(bus, "uci", method) {
                return Err(Status::Forbidden);
            }
        }
        let mut order: Vec<_> = order
            .into_iter()
            .filter(|id| Some(*id) != remove)
            .map(string)
            .collect();
        if let Some(id) = remove {
            s.invoke(
                bus,
                "uci",
                "delete",
                [("config", string(config)), ("section", string(id))],
            )
            .map_err(Status::Ubus)?;
        }
        for target in &mut updates {
            target.delete_options(bus, s)?;
        }
        for Addition {
            kind,
            values,
            after,
        } in add
        {
            let reply = s
                .invoke(
                    bus,
                    "uci",
                    "add",
                    [
                        ("config", string(config)),
                        ("type", string(kind)),
                        ("values", values),
                    ],
                )
                .map_err(Status::Ubus)?;
            let id = text(&reply, "section")
                .filter(|id| identifier(id))
                .ok_or(Status::Unavailable)?;
            if !order.is_empty() {
                let id = string(id);
                if order.contains(&id) {
                    return Err(Status::Unavailable);
                }
                if let Some(source) = after {
                    let pos = order
                        .iter()
                        .position(|x| x.as_str() == Some(source))
                        .ok_or(Status::Unavailable)?;
                    order.insert(pos + 1, id);
                } else {
                    order.push(id);
                }
            }
        }
        for target in updates {
            target.update(bus, s)?;
        }
        if !order.is_empty() {
            s.invoke(
                bus,
                "uci",
                "order",
                [("config", string(config)), ("sections", Json::Array(order))],
            )
            .map_err(Status::Ubus)?;
        }
        Ok(())
    }
}
