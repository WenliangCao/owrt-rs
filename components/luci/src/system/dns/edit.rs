//! Modal records stage only their own row. Server actions, inline rows
//! and removals parse the whole visible form. Neither accepts an
//! arbitrary (section, option) pair or implies commit/apply.
use super::super::{
    check::dns::invalid,
    patch::{Delta, Target},
    rows::Journal,
};
use super::{
    CONFIG, Config, Json, KINDS, Record, Status, TABS,
    fields::Control,
    https::{self, Binding},
    members, string, text, values,
};

fn value<'a>(form: &'a Json, key: &str) -> Result<&'a str, Status> {
    text(form, key)
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(Status::Bad)
}

fn checked(section: &str, key: &str, s: &str, required: bool) -> Result<(), Status> {
    if (required && s.is_empty())
        || invalid(section, key, s).is_some()
        || s.chars().any(char::is_control)
    {
        return Err(Status::Bad);
    }
    Ok(())
}

fn list(section: &str, key: &str, form: &Json, required: bool) -> Result<Option<Json>, Status> {
    let Json::Array(items) = form.get(key).ok_or(Status::Bad)? else {
        return Err(Status::Bad);
    };
    if items.is_empty() {
        return if required { Err(Status::Bad) } else { Ok(None) };
    }
    for v in items {
        checked(section, key, v.as_str().ok_or(Status::Bad)?, true)?;
    }
    Ok(Some(Json::Array(items.clone())))
}

fn shape(form: &Json, n: usize) -> Result<(), Status> {
    if !matches!(form, Json::Object(_)) || members(form).len() != n {
        return Err(Status::Bad);
    }
    Ok(())
}

impl Config {
    fn server(&self, old: &Json, form: &Json) -> Result<Delta, Status> {
        let mut delta = Delta::default();
        let mut count = 0;
        for tab in TABS {
            if tab.name == "dnssecopt" && !self.dnssec {
                continue;
            }
            for field in tab.fields {
                let key = field.name;
                let val = if field.active(form) {
                    count += 1;
                    match field.control {
                        Control::Off | Control::Keep | Control::On => {
                            let raw = value(form, key)?;
                            if !matches!(raw, "0" | "1") {
                                return Err(Status::Bad);
                            }
                            let keep = match field.control {
                                Control::On => raw != "1",
                                Control::Off => raw != "0",
                                _ => true,
                            };
                            keep.then(|| string(raw))
                        }
                        Control::List(_)
                        | Control::Networks
                        | Control::Addresses
                        | Control::Types => {
                            let entries = list("dnsmasq", key, form, false)?;
                            if entries.is_some()
                                && matches!(old.get(key), Some(Json::Str(_)))
                                && values(old, key) == values(form, key)
                            {
                                // Multi-select widgets also accept existing scalar bindings.
                                // Preserve the non-edited representation.
                                old.get(key).cloned()
                            } else {
                                entries
                            }
                        }
                        _ => {
                            let s = value(form, key)?;
                            checked("dnsmasq", key, s, false)?;
                            (!s.is_empty()).then(|| string(s))
                        }
                    }
                } else {
                    None
                };
                delta.change(key, old.get(key), val);
            }
        }
        shape(form, count)?;
        Ok(delta)
    }

    pub(super) fn plan(&self, command: &Json) -> Result<Journal<'_>, Status> {
        let [moves, form, op] = command.as_array().ok_or(Status::Bad)? else {
            return Err(Status::Bad);
        };
        let mut plan = Journal::new(CONFIG, self.rows.reorder(moves, &KINDS[1..])?);
        match op.as_array().ok_or(Status::Bad)? {
            [Json::Str(action), Json::Str(id), record] if *form == Json::Null => {
                match action.as_str() {
                    "add" => {
                        let kind = Record::parse(id)
                            .filter(|k| !k.inline())
                            .ok_or(Status::Bad)?;
                        let delta = kind.parse_row(&Json::Null, record)?;
                        plan.append(kind.kind(), Json::Object(delta.set));
                    }
                    "edit" => {
                        let (sid, old) = self.rows.find(id)?;
                        let kind = text(old, ".type")
                            .and_then(Record::parse)
                            .filter(|k| !k.inline())
                            .ok_or(Status::Bad)?;
                        let mut target = Target::new(CONFIG, sid);
                        target.delta = kind.parse_row(old, record)?;
                        plan.updates.push(target);
                    }
                    _ => return Err(Status::Bad),
                }
            }
            action => {
                match action {
                    [Json::Str(save)] if save == "save" => (),
                    [Json::Str(op), Json::Str(name)] if op == "instance" => {
                        plan.named(&self.rows, "dnsmasq", name)?;
                    }
                    [Json::Str(op), Json::Str(kind)] if op == "append" => {
                        let kind = Record::parse(kind)
                            .filter(|k| k.inline())
                            .ok_or(Status::Bad)?;
                        plan.append(kind.kind(), Json::Object(Vec::new()));
                    }
                    [Json::Str(op), Json::Str(id)] if op == "remove" => {
                        let (sid, row) = self.rows.find(id)?;
                        let kind = text(row, ".type").ok_or(Status::Bad)?;
                        if !KINDS.contains(&kind)
                            || (kind == "dnsmasq" && self.instances().count() <= 1)
                        {
                            return Err(Status::Bad);
                        }
                        plan.remove.push(sid);
                    }
                    _ => return Err(Status::Bad),
                }
                let mut count = 0;
                for (sid, old) in self.rows.iter() {
                    if plan.remove.contains(&sid) {
                        continue;
                    }
                    let kind = text(old, ".type").ok_or(Status::Bad)?;
                    let record = Record::parse(kind).filter(|k| k.inline());
                    if record.is_none() && kind != "dnsmasq" {
                        continue;
                    }
                    let submitted = form.get(sid).ok_or(Status::Bad)?;
                    let mut target = Target::new(CONFIG, sid);
                    target.delta = match record {
                        Some(row) => row.parse_row(old, submitted)?,
                        None => self.server(old, submitted)?,
                    };
                    plan.updates.push(target);
                    count += 1;
                }
                shape(form, count)?;
            }
        }
        plan.finish_order();
        Ok(plan)
    }
}

impl Record {
    fn parse_row(self, old: &Json, form: &Json) -> Result<Delta, Status> {
        let mut delta = Delta::default();
        let mut count = 0;
        for col in self.columns() {
            let key = col.name;
            if key == "hexdata" {
                count += store_data(&mut delta, old, form)?;
                continue;
            }
            count += 1;
            let val = if self == Self::Set && matches!(key, "name" | "domain") {
                list(self.kind(), key, form, true)?
            } else {
                let s = value(form, key)?;
                checked(self.kind(), key, s, col.required)?;
                if key == "table_family" && !matches!(s, "" | "inet" | "ip" | "ip6") {
                    return Err(Status::Bad);
                }
                (!s.is_empty()).then(|| string(s))
            };
            delta.change(key, old.get(key), val);
        }
        shape(form, count)?;
        Ok(delta)
    }
}

// Select a single encoder per record, not one writer per input. In the
// original a target-only edit silently discards the unchanged parameters;
// a raw edit writes an unused _hexdata option.
fn store_data(delta: &mut Delta, old: &Json, form: &Json) -> Result<usize, Status> {
    let old_data = text(old, "hexdata").unwrap_or_default();
    let same = text(old, "rrnumber") == text(form, "rrnumber");
    let (count, wire) = if text(form, "rrnumber") == Some("65") {
        let priority = value(form, "_svc_priority")?;
        let target = value(form, "_svc_target")?;
        let params = text(form, "_svc_params").ok_or(Status::Bad)?;
        if same
            && priority.is_empty()
            && target.is_empty()
            && params.is_empty()
            && Binding::from_hex(old_data).is_none()
        {
            // Unknown binary data survives an unrelated name edit.
            return Ok(3);
        }
        checked("dnsrr", "_svc_priority", priority, true)?;
        let binding = Binding {
            priority: priority.parse().map_err(|_| Status::Bad)?,
            target: if target.is_empty() {
                ".".into()
            } else {
                target.to_owned()
            },
            params: params
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
        };
        if binding.priority == 0 && !binding.params.is_empty() {
            return Err(Status::Bad);
        }
        (3, binding.to_hex().ok_or(Status::Bad)?)
    } else {
        let raw = text(form, "_hexdata").ok_or(Status::Bad)?;
        if same {
            // HTML text controls strip CR and LF. An unrelated name edit
            // must not rewrite an existing record with a lossy projection.
            match https::unhex(old_data) {
                None if raw.is_empty() => return Ok(1),
                Some(bytes)
                    if bytes
                        .iter()
                        .copied()
                        .filter(|b| !matches!(*b, 10 | 13))
                        .map(char::from)
                        .eq(raw.chars()) =>
                {
                    return Ok(1);
                }
                _ => (),
            }
        }
        let bytes = raw
            .chars()
            .map(|c| u8::try_from(c).map_err(|_| Status::Bad))
            .collect::<Result<Vec<_>, _>>()?;
        if bytes.len() > u16::MAX as usize {
            return Err(Status::Bad);
        }
        (1, crate::staging::hex(&bytes))
    };
    if !same || https::unhex(old_data) != https::unhex(&wire) {
        delta.change(
            "hexdata",
            old.get("hexdata"),
            (!wire.is_empty()).then(|| string(&wire)),
        );
    }
    Ok(count)
}
