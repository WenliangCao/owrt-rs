//! A switch table slot, a VLAN id and a physical port number occupy
//! three different namespaces. Keep the port form in topology order and
//! translate interface names only for ports with a mapped CPU device.
use super::super::{check::switch::FormId, patch::Target, rows::Journal};
use super::{CONFIG, Fabric, Json, Port, Snapshot, Status, members, number, text, values};
use crate::bus::string;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    Tagged,
    Untagged,
}

impl Mode {
    fn parse(value: &str) -> Result<Self, Status> {
        Ok(match value {
            "" => Self::Off,
            "t" => Self::Tagged,
            "u" => Self::Untagged,
            _ => return Err(Status::Bad),
        })
    }

    fn ifname(self, device: &str, vid: &str) -> String {
        match self {
            Self::Untagged => device.to_owned(),
            Self::Tagged | Self::Off => format!("{device}.{vid}"),
        }
    }
}

impl Port {
    pub(super) fn mode(&self, row: &Json) -> Mode {
        let id = self.id.to_string();
        for token in values(row, "ports") {
            let n = token.bytes().take_while(u8::is_ascii_digit).count();
            if token[..n] == id {
                return if token[n..].starts_with('t') {
                    Mode::Tagged
                } else {
                    Mode::Untagged
                };
            }
        }
        Mode::Off
    }
}

pub(super) struct Migration<'a> {
    pub interface: &'a str,
    pub from: String,
    pub to: String,
}

struct Plan<'a> {
    journal: Journal<'a>,
    moves: Vec<(String, String)>,
}

fn field<'a>(fields: &'a Json, key: &str) -> Result<&'a str, Status> {
    text(fields, key)
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(Status::Bad)
}

fn row<'a>(form: &'a Json, id: &str) -> Result<&'a Json, Status> {
    form.get(id)
        .filter(|x| matches!(x, Json::Object(_)))
        .ok_or(Status::Bad)
}

impl<'a> Fabric<'a> {
    fn flags(&self, fields: &Json, any_vlans: bool) -> Result<Target<'a>, Status> {
        let f = &self.features;
        let mut target = Target::new(CONFIG, self.sid);
        let mut count = 0;
        let mut mirroring = false;
        for (key, _, on, default) in f.flags() {
            count += 1;
            let enabled = match field(fields, key)? {
                "0" => false,
                "1" => true,
                _ => return Err(Status::Bad),
            };
            let value = (default != Some(enabled)).then(|| string(if enabled { on } else { "0" }));
            target.delta.change(key, self.options.get(key), value);
            mirroring |= enabled && matches!(key, "enable_mirror_rx" | "enable_mirror_tx");
        }
        if f.mirror {
            for key in ["mirror_source_port", "mirror_monitor_port"] {
                let value = if mirroring {
                    count += 1;
                    let raw = field(fields, key)?;
                    if !self.ports.iter().any(|port| port.id.to_string() == raw) {
                        return Err(Status::Bad);
                    }
                    Some(string(raw))
                } else {
                    None
                };
                target.delta.change(key, self.options.get(key), value);
            }
        }
        if f.extended && any_vlans {
            target.delta.change(
                "enable_vlan4k",
                self.options.get("enable_vlan4k"),
                Some(string("1")),
            );
        }
        if members(fields).len() != count {
            return Err(Status::Bad);
        }
        Ok(target)
    }

    fn add(&self, plan: &mut Plan<'a>, used: &BTreeSet<FormId>) -> Result<(), Status> {
        // handleAdd proposes a second id, but the original Map.save()
        // then parses a row that has no input yet. Only the table slot
        // survives. The next Save materializes the implicit id.
        let slot = self
            .vlans
            .iter()
            .filter_map(|(_, r)| number(r.get("vlan")))
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(Status::Bad)?;
        let id = FormId::parse(&slot.to_string(), self.features.bounds).ok_or(Status::Bad)?;
        if used.contains(&id) {
            return Err(Status::Bad);
        }
        plan.journal.append(
            "switch_vlan",
            Json::Object(vec![
                ("device".into(), string(self.name)),
                ("vlan".into(), string(slot.to_string())),
            ]),
        );
        Ok(())
    }

    fn rows(
        &self,
        form: &Json,
        remove: Option<&str>,
        append: bool,
        plan: &mut Plan<'a>,
    ) -> Result<(), Status> {
        let mut used = BTreeSet::new();
        let mut untagged = BTreeSet::new();

        for &(id, stored) in &self.vlans {
            let posted = row(form, id)?;
            if Some(id) == remove {
                plan.journal.remove.push(id);
                continue;
            }
            if members(posted).len() != 2 + self.ports.len() {
                return Err(Status::Bad);
            }
            let raw = field(posted, "vid")?;
            let vid = FormId::parse(raw, self.features.bounds).ok_or(Status::Bad)?;
            if !used.insert(vid) {
                return Err(Status::Bad);
            }
            let mut target = Target::new(CONFIG, id);
            let option = self.features.key();
            target
                .delta
                .change(option, stored.get(option), Some(string(raw)));
            let desc = field(posted, "description")?;
            target.delta.change(
                "description",
                stored.get("description"),
                (!desc.is_empty()).then(|| string(desc)),
            );
            let mut ports = Vec::new();
            for port in &self.ports {
                let key = port.id.to_string();
                let mode = Mode::parse(field(posted, &key)?)?;
                match mode {
                    Mode::Tagged => ports.push(format!("{key}t")),
                    Mode::Untagged => {
                        if !untagged.insert(port.id) {
                            return Err(Status::Bad);
                        }
                        ports.push(key);
                    }
                    Mode::Off => {}
                }
                if let Some(device) = port.device.as_deref() {
                    let old = port.mode(stored).ifname(device, self.features.id(stored));
                    let new = mode.ifname(device, raw);
                    if old != new {
                        plan.moves.push((old, new))
                    }
                }
            }
            target.delta.change(
                "ports",
                stored.get("ports"),
                (!ports.is_empty()).then(|| string(ports.join(" "))),
            );
            plan.journal.updates.push(target);
        }
        if append {
            self.add(plan, &used)?;
        }
        plan.journal
            .updates
            .push(self.flags(row(form, self.sid)?, !used.is_empty() || append)?);
        Ok(())
    }
}

impl<'a> Snapshot<'a> {
    pub(super) fn plan(&self, command: &Json) -> Result<(Journal<'a>, Vec<Migration<'a>>), Status> {
        let [action, form] = command.as_array().ok_or(Status::Bad)? else {
            return Err(Status::Bad);
        };
        let (remove, add) = match action.as_array().ok_or(Status::Bad)? {
            [Json::Str(op)] if op == "save" => (None, None),
            [Json::Str(op), Json::Str(id)] if op == "remove" => (Some(id.as_str()), None),
            [Json::Str(op), Json::Str(id)] if op == "add" => (None, Some(id.as_str())),
            _ => return Err(Status::Bad),
        };
        let mut plan = Plan {
            journal: Journal::new(CONFIG, Vec::new()),
            moves: Vec::new(),
        };
        let mut names = BTreeSet::new();
        let mut count = 0;
        for fabric in &self.fabrics {
            if !names.insert(fabric.name) {
                return Err(Status::Bad);
            }
            count += 1 + fabric.vlans.len();
            fabric.rows(form, remove, add == Some(fabric.sid), &mut plan)?;
        }
        if members(form).len() != count
            || remove.is_some() == plan.journal.remove.is_empty()
            || add.is_some() == plan.journal.add.is_empty()
        {
            return Err(Status::Bad);
        }
        // A later rename sees the result of earlier renames on this form.
        // Store a single delta per affected interface, keeping notices in
        // the traversal order of the actual transitions.
        let mut notices = Vec::new();
        let mut changed = BTreeMap::new();
        for (from, to) in plan.moves {
            for (id, section) in self
                .rows
                .iter()
                .filter(|(_, r)| text(r, ".type") == Some("interface"))
            {
                let current = changed
                    .get(id)
                    .map(|s: &String| s.split_whitespace().collect())
                    .unwrap_or_else(|| values(section, "ifname"));
                if !current.contains(&from.as_str()) {
                    continue;
                }
                let names = current
                    .into_iter()
                    .map(|name| if name == from { to.as_str() } else { name })
                    .collect::<Vec<_>>()
                    .join(" ");
                changed.insert(id, names);
                notices.push(Migration {
                    interface: id,
                    from: from.clone(),
                    to: to.clone(),
                });
            }
        }
        for (id, names) in changed {
            let (_, stored) = self.rows.find(id)?;
            let mut target = Target::new(CONFIG, id);
            target
                .delta
                .change("ifname", stored.get("ifname"), Some(string(names)));
            plan.journal.updates.push(target);
        }
        Ok((plan.journal, notices))
    }
}
