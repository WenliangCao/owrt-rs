//! A modal parses only its own options. Grid actions instead parse every
//! inline Disable checkbox. Clone copies the *stored* row (including vendor
//! fields), inserts it after its source and then applies the inline flags.
use super::super::{
    check::routing::invalid,
    patch::{Delta, Target},
    rows::Journal,
};
use super::{CONFIG, Config, Json, Kind, Status, members, string, target, text};

fn detail(
    kind: Kind,
    row: &Json,
    values: &Json,
    mut offered: impl FnMut(&str) -> bool,
) -> Result<Delta, Status> {
    if members(values).len() != kind.fields().count() {
        return Err(Status::Bad);
    }
    let mut delta = Delta::default();
    for k in kind.fields() {
        let raw = text(values, k).ok_or(Status::Bad)?;
        let old = row.get(k);
        let new = match k {
            "onlink" | "invert" => match raw {
                "1" => Some(string(raw)),
                "0" => None,
                _ => return Err(Status::Bad),
            },
            _ => {
                if invalid(k, kind.v6(), raw).is_some() {
                    return Err(Status::Bad);
                }
                match k {
                    "target" => {
                        if raw == target(row, kind.v6()) {
                            continue;
                        }
                        delta.change("netmask", row.get("netmask"), None);
                    }
                    "interface" | "in" | "out"
                        if !raw.is_empty() && text(row, k) != Some(raw) && !offered(raw) =>
                    {
                        return Err(Status::Bad);
                    }
                    "type" | "action"
                        if !raw.is_empty()
                            && text(row, k) != Some(raw)
                            && !kind.actions().contains(&raw) =>
                    {
                        return Err(Status::Bad);
                    }
                    _ => (),
                }
                (!raw.is_empty()).then(|| string(raw))
            }
        };
        delta.change(k, old, new);
    }
    Ok(delta)
}

impl Config {
    fn find(&self, id: &str) -> Result<(&str, Kind, &Json), Status> {
        self.entries()
            .find(|(name, ..)| *name == id)
            .ok_or(Status::Bad)
    }
    pub(super) fn plan(
        &self,
        command: &Json,
        offered: impl FnMut(&str) -> bool,
    ) -> Result<Journal<'_>, Status> {
        let [moves, flags, action] = command.as_array().ok_or(Status::Bad)? else {
            return Err(Status::Bad);
        };
        let order = self.rows.reorder(moves, &Kind::ALL.map(Kind::name))?;
        let mut plan = Journal::new(CONFIG, order);
        match action.as_array().ok_or(Status::Bad)? {
            [Json::Str(op), Json::Str(name), values] if op == "add" && flags == &Json::Null => {
                let kind = Kind::parse(name)?;
                let delta = detail(kind, &Json::Null, values, offered)?;
                plan.append(kind.name(), Json::Object(delta.set));
                return Ok(plan);
            }
            [Json::Str(op), Json::Str(sid), values] if op == "edit" && flags == &Json::Null => {
                let (id, kind, row) = self.find(sid)?;
                let mut update = Target::new(CONFIG, id);
                update.delta = detail(kind, row, values, offered)?;
                plan.updates.push(update);
                return Ok(plan);
            }
            [Json::Str(op)] if op == "save" => (),
            [Json::Str(op), Json::Str(sid)] if op == "remove" => {
                plan.remove = Some(self.find(sid)?.0)
            }
            [Json::Str(op), Json::Str(sid)] if op == "clone" => {
                let (id, kind, row) = self.find(sid)?;
                let values = members(row)
                    .iter()
                    .filter(|(k, _)| !k.starts_with('.'))
                    .cloned()
                    .collect();
                plan.insert_after(&self.rows, id, kind.name(), Json::Object(values));
            }
            _ => return Err(Status::Bad),
        }
        if !matches!(flags, Json::Object(_)) || members(flags).len() != self.entries().count() {
            return Err(Status::Bad);
        }
        for (id, _, row) in self.entries() {
            let Some(Json::Bool(disabled)) = flags.get(id) else {
                return Err(Status::Bad);
            };
            if plan.remove != Some(id) {
                let mut update = Target::new(CONFIG, id);
                update.delta.change(
                    "disabled",
                    row.get("disabled"),
                    disabled.then(|| string("1")),
                );
                plan.updates.push(update);
            }
        }
        Ok(plan)
    }
}
