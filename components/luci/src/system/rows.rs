//! UCI orders a package, not just the visible table. Validate identities
//! once, then replay relative moves only between members of the same grid.
use super::{
    members,
    patch::{Delta, Target},
    text,
};

use crate::{
    bus::{Call, string},
    cgi::Status,
    session::Session,
};
use owrt_ubus::json::Json;
use sha2::{Digest, Sha256};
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
        self.reorder_visible(moves, allowed, |_| true)
    }

    fn reorder_visible(
        &self,
        moves: &Json,
        allowed: &[&str],
        visible: impl Fn(&Json) -> bool,
    ) -> Result<Vec<&str>, Status> {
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
            if !visible(a)
                || !visible(b)
                || !allowed.contains(&kind)
                || text(b, ".type") != Some(kind)
            {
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
    name: Option<String>,
}

// Validate the whole request before entering this RPC boundary. A later
// provider failure may leave a partial session journal; never apply here.
pub(super) struct Journal<'a> {
    config: &'static str,
    pub remove: Vec<&'a str>,
    pub add: Vec<Addition<'a>>,
    pub updates: Vec<Target<'a>>,
    order: Vec<&'a str>,
}

impl<'a> Journal<'a> {
    pub(super) fn new(config: &'static str, order: Vec<&'a str>) -> Self {
        Self {
            config,
            remove: Vec::new(),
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
            name: None,
        });
    }
    // A named instance must not replace a section of another type, or
    // silently become anonymous when the provider rejects its name.
    pub(super) fn named(
        &mut self,
        rows: &Rows,
        kind: &'static str,
        name: &str,
    ) -> Result<(), Status> {
        self.named_values(rows, kind, name, Json::Object(Vec::new()))
    }
    pub(super) fn named_values(
        &mut self,
        rows: &Rows,
        kind: &'static str,
        name: &str,
        values: Json,
    ) -> Result<(), Status> {
        if !identifier(name)
            || rows.find(name).is_ok()
            || self
                .add
                .iter()
                .any(|item| item.name.as_deref() == Some(name))
        {
            return Err(Status::Bad);
        }
        self.add.push(Addition {
            kind,
            values,
            after: None,
            name: Some(name.to_owned()),
        });
        Ok(())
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
            name: None,
        });
    }

    pub(super) fn finish_order(&mut self) {
        if !self.remove.is_empty() || self.updates.iter().any(|t| !t.delta.remove.is_empty()) {
            self.order.clear();
            for addition in &mut self.add {
                addition.after = None;
            }
        }
    }

    pub(super) fn stage(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        self.prepare(bus, s)?.stage(bus, s)
    }

    // A caller preparing several packages must also preflight each
    // package grant; a method grant alone is insufficient.
    pub(super) fn prepare_writable(
        self,
        bus: &mut impl Call,
        s: &Session,
    ) -> Result<Prepared<'a>, Status> {
        if (!self.order.is_empty()
            || !self.remove.is_empty()
            || !self.add.is_empty()
            || self
                .updates
                .iter()
                .any(|t| !t.delta.set.is_empty() || !t.delta.remove.is_empty()))
            && !s.has(bus, "uci", self.config, "write")
        {
            return Err(Status::Forbidden);
        }
        self.prepare(bus, s)
    }

    /// Check every RPC before a multi-package edit can create its first
    /// dependent section. The validated journal cannot be extended.
    pub(super) fn prepare(self, bus: &mut impl Call, s: &Session) -> Result<Prepared<'a>, Status> {
        let Self {
            remove,
            add,
            updates,
            order,
            ..
        } = &self;
        if add
            .iter()
            .filter_map(|item| item.after)
            .any(|source| remove.contains(&source) || !order.contains(&source))
        {
            return Err(Status::Bad);
        }
        let delete = !remove.is_empty() || updates.iter().any(|t| !t.delta.remove.is_empty());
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
        Ok(Prepared(self))
    }
}

pub(super) struct Prepared<'a>(Journal<'a>);

impl Prepared<'_> {
    pub(super) fn stage(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        let Journal {
            config,
            remove,
            add,
            mut updates,
            order,
        } = self.0;
        let mut order: Vec<_> = order
            .into_iter()
            .filter(|id| !remove.contains(id))
            .map(string)
            .collect();
        for id in remove {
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
            name,
        } in add
        {
            let a = ("config", string(config));
            let b = ("type", string(kind));
            let c = ("values", values);
            let reply = match name.as_deref() {
                Some(id) => s.invoke(bus, "uci", "add", [a, b, c, ("name", string(id))]),
                None => s.invoke(bus, "uci", "add", [a, b, c]),
            }
            .map_err(Status::Ubus)?;
            let id = text(&reply, "section")
                .filter(|id| {
                    identifier(id) && name.as_deref().is_none_or(|expected| expected == *id)
                })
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

/// A grid displays only part of a package. Revision includes the invisible
/// order but not the values of unrelated sections.
impl Rows {
    pub(super) fn revision(&self, kinds: &[&str]) -> String {
        let mut hash = Sha256::new();
        for (id, row) in self.iter() {
            let ty = text(row, ".type").unwrap_or_default();
            hash.update(id);
            hash.update([0]);
            hash.update(ty);
            hash.update([0]);
            if kinds.contains(&ty) {
                hash.update(row.to_bytes());
                hash.update([0]);
            }
        }
        crate::staging::hex(&hash.finalize())
    }

    /// The grid and its modal are distinct save scopes. Clone reads the
    /// stored values before the inline flags. LuCI's uci.reorderSections()
    /// skips a package when this same save also deletes a section or option,
    /// even if that deletion just removed an explicit default.
    pub(super) fn plan(
        &self,
        config: &'static str,
        kinds: &[&'static str],
        flag: Flag,
        command: &Json,
        detail: impl FnOnce(&'static str, &Json, &Json) -> Result<Delta, Status>,
    ) -> Result<Journal<'_>, Status> {
        self.plan_visible(config, kinds, flag, command, |_| true, detail)
    }

    /// Some sections share their UCI type with a hidden, non-editable
    /// legacy layout. Keep those sections in the package order, but never
    /// allow them as action targets or drag anchors.
    pub(super) fn plan_visible(
        &self,
        config: &'static str,
        kinds: &[&'static str],
        flag: Flag,
        command: &Json,
        visible: impl Fn(&Json) -> bool,
        detail: impl FnOnce(&'static str, &Json, &Json) -> Result<Delta, Status>,
    ) -> Result<Journal<'_>, Status> {
        let [moves, flags, action] = command.as_array().ok_or(Status::Bad)? else {
            return Err(Status::Bad);
        };
        let rows = || {
            self.iter().filter(|(_, r)| {
                visible(r) && text(r, ".type").is_some_and(|ty| kinds.contains(&ty))
            })
        };
        let find = |id: &str| rows().find(|(k, _)| *k == id).ok_or(Status::Bad);
        let kind = |name: &str| {
            kinds
                .iter()
                .copied()
                .find(|k| *k == name)
                .ok_or(Status::Bad)
        };
        let mut plan = Journal::new(config, self.reorder_visible(moves, kinds, &visible)?);
        match action.as_array().ok_or(Status::Bad)? {
            [Json::Str(op), Json::Str(name), values] if op == "add" && flags == &Json::Null => {
                let ty = kind(name)?;
                let delta = detail(ty, &Json::Null, values)?;
                plan.append(ty, Json::Object(delta.set));
            }
            [Json::Str(op), Json::Str(sid), values] if op == "edit" && flags == &Json::Null => {
                let (id, row) = find(sid)?;
                let mut target = Target::new(config, id);
                target.delta = detail(kind(text(row, ".type").ok_or(Status::Bad)?)?, row, values)?;
                plan.updates.push(target);
            }
            other => {
                match other {
                    [Json::Str(op)] if op == "save" => (),
                    [Json::Str(op), Json::Str(sid)] if op == "remove" => {
                        plan.remove.push(find(sid)?.0)
                    }
                    [Json::Str(op), Json::Str(sid)] if op == "clone" => {
                        let (id, row) = find(sid)?;
                        let ty = kind(text(row, ".type").ok_or(Status::Bad)?)?;
                        let values = members(row)
                            .iter()
                            .filter(|(k, _)| !k.starts_with('.'))
                            .cloned()
                            .collect();
                        plan.insert_after(self, id, ty, Json::Object(values));
                    }
                    _ => return Err(Status::Bad),
                }
                if !matches!(flags, Json::Object(_)) || members(flags).len() != rows().count() {
                    return Err(Status::Bad);
                }
                let (key, off, on) = match flag {
                    Flag::Disabled => ("disabled", None, Some("1")),
                    Flag::Enabled => ("enabled", Some("0"), None),
                    Flag::ExplicitEnabled => ("enabled", Some("0"), Some("1")),
                };
                for (id, row) in rows() {
                    let Some(Json::Bool(checked)) = flags.get(id) else {
                        return Err(Status::Bad);
                    };
                    if !plan.remove.contains(&id) {
                        let mut target = Target::new(config, id);
                        target.delta.change(
                            key,
                            row.get(key),
                            (if *checked { on } else { off }).map(string),
                        );
                        plan.updates.push(target);
                    }
                }
            }
        }
        plan.finish_order();
        Ok(plan)
    }
}

pub(super) enum Flag {
    Enabled,
    ExplicitEnabled,
    Disabled,
}
