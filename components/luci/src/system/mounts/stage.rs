//! Modal fields are one selector (UUID, label or path), not three
//! independent options. Globals and inline toggles save in the same request.
use super::super::{
    patch::{Delta, Target},
    rows::Journal,
};
use super::{
    BTreeSet, CONFIG, Config, FLAGS, Json, Kind, Status, members, safe_path, string, text,
};

enum Source<'a> {
    Uuid(&'a str),
    Label(&'a str),
    Path(&'a str),
    None,
}

fn value<'a>(fields: &'a Json, key: &str) -> Result<&'a str, Status> {
    text(fields, key)
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(Status::Bad)
}

fn flag(fields: &Json, key: &str) -> Result<Json, Status> {
    match fields.get(key) {
        Some(Json::Bool(on)) => Ok(string(if *on { "1" } else { "0" })),
        _ => Err(Status::Bad),
    }
}

impl<'a> Source<'a> {
    fn parse(values: &'a Json) -> Result<Self, Status> {
        let key = value(values, "match")?;
        let v = value(values, "value")?;
        match key {
            "uuid" if !v.is_empty() => Ok(Self::Uuid(v)),
            "label" if !v.is_empty() => Ok(Self::Label(v)),
            "device" if safe_path(v) && v != "/" => Ok(Self::Path(v)),
            "" if v.is_empty() => Ok(Self::None),
            _ => Err(Status::Bad),
        }
    }
    fn diff(&self, old: &Json, delta: &mut Delta) {
        let (uuid, label, device) = match self {
            Self::Uuid(v) => (Some(*v), None, None),
            Self::Label(v) => (None, Some(*v), None),
            Self::Path(v) => (None, None, Some(*v)),
            Self::None => (None, None, None),
        };
        for (key, v) in [("uuid", uuid), ("label", label), ("device", device)] {
            delta.change(key, old.get(key), v.map(string));
        }
    }
}

fn detail(
    kind: Kind,
    old: &Json,
    values: &Json,
    types: impl FnOnce() -> Result<BTreeSet<String>, Status>,
) -> Result<Delta, Status> {
    if members(values).len() != if kind == Kind::Mount { 6 } else { 3 } {
        return Err(Status::Bad);
    }
    let mut delta = Delta::default();
    delta.change(
        "enabled",
        old.get("enabled"),
        Some(flag(values, "enabled")?),
    );
    Source::parse(values)?.diff(old, &mut delta);
    if kind == Kind::Mount {
        let target = value(values, "target")?;
        if !safe_path(target) {
            return Err(Status::Bad);
        }
        let fstype = value(values, "fstype")?;
        if !fstype.is_empty() && text(old, "fstype") != Some(fstype) && !types()?.contains(fstype) {
            return Err(Status::Bad);
        }
        for (k, v) in [
            ("target", target),
            ("fstype", fstype),
            ("options", value(values, "options")?),
        ] {
            delta.change(k, old.get(k), (!v.is_empty()).then(|| string(v)));
        }
    }
    Ok(delta)
}

impl Config {
    pub(super) fn plan(
        &self,
        globals: &Json,
        enabled: &Json,
        moves: &Json,
        edit: &Json,
        types: impl FnOnce() -> Result<BTreeSet<String>, Status>,
    ) -> Result<Journal<'_>, Status> {
        let order = self.rows.reorder(moves, &["mount", "swap"])?;
        let mut plan = Journal::new(CONFIG, order);
        if members(globals).len() != self.globals().count()
            || !matches!(enabled, Json::Object(_))
            || members(enabled).len() != self.editable().count()
        {
            return Err(Status::Bad);
        }
        for (id, row) in self.globals() {
            let values = globals.get(id).ok_or(Status::Bad)?;
            if members(values).len() != FLAGS.len() {
                return Err(Status::Bad);
            }
            let mut target = Target::new(CONFIG, id);
            for (key, ..) in FLAGS {
                target
                    .delta
                    .change(key, row.get(key), Some(flag(values, key)?));
            }
            if id.is_empty() {
                plan.add.push(("global", Json::Object(target.delta.set)));
            } else {
                plan.updates.push(target);
            }
        }
        let mut edited = None;
        match edit.as_array().ok_or(Status::Bad)? {
            [] => {}
            [Json::Str(op), Json::Str(id)] if op == "remove" => {
                plan.remove = Some(self.editor(id)?.0);
            }
            [Json::Str(op), Json::Str(kind), values] if op == "add" => {
                let kind = Kind::parse(kind)?;
                let delta = detail(kind, &Json::Null, values, types)?;
                plan.add.push((kind.name(), Json::Object(delta.set)));
            }
            [Json::Str(op), Json::Str(id), values] if op == "edit" => {
                let (id, kind, old) = self.editor(id)?;
                let mut target = Target::new(CONFIG, id);
                target.delta = detail(kind, old, values, types)?;
                plan.updates.push(target);
                edited = Some(id);
            }
            _ => return Err(Status::Bad),
        }
        for (id, row) in self.editable() {
            let on = flag(enabled, id)?;
            if plan.remove == Some(id) || edited == Some(id) {
                continue;
            }
            let mut target = Target::new(CONFIG, id);
            target.delta.change("enabled", row.get("enabled"), Some(on));
            plan.updates.push(target);
        }
        Ok(plan)
    }
}
