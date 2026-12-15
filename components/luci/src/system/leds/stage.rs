//! Resolve LED identities against a fresh session read. A drag can name
//! two LED rows, never an index into the surrounding system package.
use super::super::patch::{Delta, Target};
use super::{
    COLUMNS, CONDITIONAL, Call, Grid, Json, Lights, MODES, Session, Status, Trigger, members,
    string, text,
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
    pub(super) fn plan(
        &self,
        command: &Json,
        moves: &Json,
        lights: impl FnOnce() -> Result<Lights, Status>,
    ) -> Result<Plan<'_>, Status> {
        let mut order = self.0.reorder(moves, &["led"])?;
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
        let mut journal = super::super::rows::Journal::new("system", self.order);
        match self.edit {
            Edit::Save => {}
            Edit::Delete(id) => journal.remove = Some(id),
            Edit::Add(values) => journal.add.push(("led", values)),
            Edit::Update(target) => journal.updates.push(target),
        }
        journal.stage(bus, s)
    }
}
