//! Resolve LED identities against a fresh session read. A drag can name
//! two LED rows, never an index into the surrounding system package.
use super::super::patch::{Delta, Target};
use super::{
    COLUMNS, CONDITIONAL, Call, Grid, Json, Lights, MODES, Session, Status, Trigger, identifier,
    members, string, text,
};

pub(super) enum Edit<'a> {
    Save,
    Add(Json),
    Delete(&'a str),
    Update(Target<'a>),
}

pub(super) struct Plan<'a> {
    pub edit: Edit<'a>,
    pub order: Vec<&'a str>,
}

fn scalar<'a>(input: &'a Json, key: &str) -> Result<&'a str, Status> {
    let value = text(input, key).ok_or(Status::Bad)?;
    if value.contains(['\0', '\r', '\n']) {
        return Err(Status::Bad);
    }
    Ok(value)
}

fn modes(input: &Json) -> Result<Option<Json>, Status> {
    let values = input
        .get("mode")
        .and_then(Json::as_array)
        .ok_or(Status::Bad)?;
    // Checkbox order, not request order, is the list order in UCI.
    let selected: Vec<_> = MODES
        .iter()
        .filter(|(name, _)| values.iter().any(|v| v.as_str() == Some(*name)))
        .map(|(name, _)| string(*name))
        .collect();
    if selected.len() != values.len() {
        return Err(Status::Bad);
    }
    Ok((!selected.is_empty()).then_some(Json::Array(selected)))
}

fn value(input: &Json, key: &str) -> Result<Option<Json>, Status> {
    if key == "mode" {
        return modes(input);
    }
    let v = scalar(input, key)?;
    match key {
        "default" | "inverted" if !matches!(v, "0" | "1") => Err(Status::Bad),
        "inverted" if v == "0" => Ok(None),
        _ if v.is_empty() => Ok(None),
        "dev"
            if v.len() >= 16
                || matches!(v, "." | "..")
                || v.chars()
                    .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | ':')) =>
        {
            Err(Status::Bad)
        }
        _ => Ok(Some(string(v))),
    }
}

fn contains_mode(mode: &Json, name: &str) -> bool {
    match mode {
        Json::Str(s) => s.split_whitespace().any(|item| item == name),
        Json::Array(list) => list.iter().any(|v| v.as_str() == Some(name)),
        _ => false,
    }
}

fn has_extra_modes(mode: &Json) -> bool {
    let unknown = |item: &str| !MODES.iter().any(|(name, _)| *name == item);
    match mode {
        Json::Str(s) => s.split_whitespace().any(unknown),
        Json::Array(list) => list.iter().filter_map(Json::as_str).any(unknown),
        _ => false,
    }
}

impl Lights {
    pub(super) fn edit(&self, old: &Json, input: &Json) -> Result<Delta, Status> {
        let name = scalar(input, "sysfs")?;
        let tag = scalar(input, "trigger")?;
        let trigger = self.triggers.iter().copied().find(|t| t.name() == tag);
        // A temporarily absent device or third-party trigger may be kept
        // exactly as is, never selected for another row.
        if (!self.names.contains(name) || trigger.is_none())
            && (text(old, "sysfs") != Some(name) || text(old, "trigger") != Some(tag))
        {
            return Err(Status::Bad);
        }
        let visible = trigger.map(Trigger::inputs).unwrap_or_default();
        if members(input).len() != COLUMNS.len() + visible.len() {
            return Err(Status::Bad);
        }
        let mut delta = Delta::default();
        for key in COLUMNS.into_iter().chain(visible.iter().copied()) {
            let replacement = value(input, key)?;
            if key == "mode"
                && let Some(mode) = old.get(key)
                && has_extra_modes(mode)
            {
                // Never silently drop vendor-specific modes on an unrelated
                // edit. The client cannot invent a new mode, either.
                let known = MODES
                    .iter()
                    .filter(|(name, _)| contains_mode(mode, name))
                    .map(|(name, _)| string(*name))
                    .collect::<Vec<_>>();
                if replacement
                    .as_ref()
                    .and_then(Json::as_array)
                    .unwrap_or_default()
                    != known
                {
                    return Err(Status::Bad);
                }
                continue;
            }
            delta.change(key, old.get(key), replacement);
        }
        if trigger.is_some() {
            for key in CONDITIONAL {
                if !visible.contains(&key) {
                    delta.change(key, old.get(key), None);
                }
            }
        }
        Ok(delta)
    }
}

impl Grid {
    fn reorder(&self, moves: &Json) -> Result<Vec<&str>, Status> {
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
            let (from, _) = self.find(from)?;
            let (to, _) = self.find(to)?;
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

    pub(super) fn plan(
        &self,
        command: &Json,
        moves: &Json,
        lights: impl FnOnce() -> Result<Lights, Status>,
    ) -> Result<Plan<'_>, Status> {
        let mut order = self.reorder(moves)?;
        let edit = match command.as_array().ok_or(Status::Bad)? {
            [Json::Str(op)] if op == "save" => Edit::Save,
            [Json::Str(op), Json::Str(id)] if op == "remove" => {
                let (id, _) = self.find(id)?;
                order.retain(|k| *k != id);
                Edit::Delete(id)
            }
            [Json::Str(op), values] if op == "add" => {
                let delta = lights()?.edit(&Json::Null, values)?;
                Edit::Add(Json::Object(delta.set))
            }
            [Json::Str(op), Json::Str(id), values] if op == "edit" => {
                let (id, old) = self.find(id)?;
                let mut target = Target::new("system", id);
                target.delta = lights()?.edit(old, values)?;
                Edit::Update(target)
            }
            _ => return Err(Status::Bad),
        };
        Ok(Plan { edit, order })
    }
}

impl Plan<'_> {
    pub(super) fn stage(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        let (add, delete, set) = match &self.edit {
            Edit::Save => (false, false, false),
            Edit::Add(_) => (true, false, false),
            Edit::Delete(_) => (false, true, false),
            Edit::Update(t) => (false, !t.delta.remove.is_empty(), !t.delta.set.is_empty()),
        };
        for (needed, method) in [
            (delete, "delete"),
            (add, "add"),
            (set, "set"),
            (!self.order.is_empty(), "order"),
        ] {
            if needed && !s.permits(bus, "uci", method) {
                return Err(Status::Forbidden);
            }
        }
        let mut order: Vec<_> = self.order.iter().map(|id| string(*id)).collect();
        match self.edit {
            Edit::Save => {}
            Edit::Delete(id) => {
                s.invoke(
                    bus,
                    "uci",
                    "delete",
                    [("config", string("system")), ("section", string(id))],
                )
                .map_err(Status::Ubus)?;
            }
            Edit::Add(values) => {
                let reply = s
                    .invoke(
                        bus,
                        "uci",
                        "add",
                        [
                            ("config", string("system")),
                            ("type", string("led")),
                            ("values", values),
                        ],
                    )
                    .map_err(Status::Ubus)?;
                let id = text(&reply, "section")
                    .filter(|id| identifier(id))
                    .ok_or(Status::Unavailable)?;
                if !order.is_empty() {
                    if self.order.contains(&id) {
                        return Err(Status::Unavailable);
                    }
                    order.push(string(id));
                }
            }
            Edit::Update(mut target) => {
                target.delete_options(bus, s)?;
                target.update(bus, s)?;
            }
        }
        // Each call stages only the requesting user's journal. A later
        // failure does not imply rollback, and must not trigger Apply.
        if !order.is_empty() {
            s.invoke(
                bus,
                "uci",
                "order",
                [
                    ("config", string("system")),
                    ("sections", Json::Array(order)),
                ],
            )
            .map_err(Status::Ubus)?;
        }
        Ok(())
    }
}
