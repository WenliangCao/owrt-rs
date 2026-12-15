//! A modal parses only its own options. Grid actions instead parse every
//! inline Disable checkbox. Clone copies the *stored* row (including vendor
//! fields), inserts it after its source and then applies the inline flags.
use super::super::{
    check::routing::invalid,
    patch::Delta,
    rows::{Flag, Journal},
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
    pub(super) fn plan(
        &self,
        command: &Json,
        offered: impl FnMut(&str) -> bool,
    ) -> Result<Journal<'_>, Status> {
        self.rows.plan(
            CONFIG,
            &Kind::ALL.map(Kind::name),
            Flag::Disabled,
            command,
            |name, row, values| detail(Kind::parse(name)?, row, values, offered),
        )
    }
}
