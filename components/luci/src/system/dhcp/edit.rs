//! Compile one edit after rereading the session and the live network.
//! A host or PXE modal must not validate or submit unrelated inline rows.
use super::super::{
    check::{
        dhcp::{Pool, relay},
        ipv4,
    },
    instances::{checked, list, server, shape, value},
    patch::{Delta, Target},
    rows::Journal,
};
use super::{
    CONFIG, Config, Context, Grid, Json, Status,
    fields::{Cell, DNSMASQ, ODHCPD},
    string, text, values,
};

fn matched(rows: &[String], key: &str) -> bool {
    rows.iter().any(|s| s == key)
}

impl Config {
    fn host(&self, id: Option<&str>, record: &Json, ctx: &Context) -> Result<(), Status> {
        let ip = value(record, "ip")?;
        let macs = values(record, "mac");
        if macs.is_empty() && value(record, "name")?.is_empty() {
            return Err(Status::Bad);
        }
        let assigned = !matches!(ip, "" | "ignore");
        if assigned {
            let addr = ipv4(ip).ok_or(Status::Bad)?;
            if !ctx
                .pools
                .iter()
                .any(|(ip, prefix)| Pool::new(ip, *prefix).is_some_and(|pool| pool.contains(addr)))
            {
                return Err(Status::Bad);
            }
        }
        for (sid, old) in self.sections("host") {
            if id == Some(sid) {
                continue;
            }
            if (assigned && text(old, "ip") == Some(ip))
                || values(old, "mac")
                    .iter()
                    .any(|m| macs.iter().any(|s| s.eq_ignore_ascii_case(m)))
            {
                return Err(Status::Bad);
            }
        }
        Ok(())
    }

    fn record(
        &self,
        grid: Grid,
        id: Option<&str>,
        old: &Json,
        row: &Json,
        ctx: &Context,
    ) -> Result<Delta, Status> {
        let mut delta = Delta::default();
        shape(row, grid.columns().len())?;
        for col in grid.columns() {
            let key = col.name;
            let val = match col.cell {
                Cell::Tokens | Cell::Options(_) => {
                    let next = list(grid.kind(), key, row, col.required)?;
                    // LuCI accepts a space-separated MAC setting or UCI
                    // list. Editing a label does not convert the encoding.
                    if next.is_some()
                        && matches!(old.get(key), Some(Json::Str(_)))
                        && values(old, key) == values(row, key)
                    {
                        old.get(key).cloned()
                    } else {
                        next
                    }
                }
                Cell::Flag => match value(row, key)? {
                    "0" => None,
                    "1" => Some(string("1")),
                    _ => return Err(Status::Bad),
                },
                _ => {
                    let raw = value(row, key)?;
                    checked(grid.kind(), key, raw, col.required)?;
                    (!raw.is_empty()).then(|| string(raw))
                }
            };
            delta.change(key, old.get(key), val)
        }
        match grid {
            Grid::Host => self.host(id, row, ctx)?,
            Grid::Relay => {
                let local = value(row, "local_addr")?;
                if !matched(&ctx.addresses, local)
                    || relay(local, value(row, "server_addr")?).is_some()
                {
                    return Err(Status::Bad);
                }
            }
            _ => (),
        }
        Ok(delta)
    }

    pub(super) fn plan(&self, command: &Json, ctx: &Context) -> Result<Journal<'_>, Status> {
        let [moves, form, op] = command.as_array().ok_or(Status::Bad)? else {
            return Err(Status::Bad);
        };
        let grids = Grid::ALL
            .into_iter()
            .filter(|g| *g != Grid::Boot && self.visible(*g))
            .map(Grid::kind)
            .collect::<Vec<_>>();
        let mut plan = Journal::new(CONFIG, self.rows.reorder(moves, &grids)?);
        let op = op.as_array().ok_or(Status::Bad)?;
        if *form == Json::Null {
            let [Json::Str(action), Json::Str(key), record] = op else {
                return Err(Status::Bad);
            };
            let modal = |k: &str| {
                Grid::parse(k)
                    .filter(|g| !g.inline() && self.visible(*g))
                    .ok_or(Status::Bad)
            };
            match action.as_str() {
                "add" => {
                    let grid = modal(key)?;
                    let edit = self.record(grid, None, &Json::Null, record, ctx)?;
                    plan.append(grid.kind(), Json::Object(edit.set));
                }
                "edit" => {
                    let (sid, old) = self.rows.find(key)?;
                    let grid = modal(text(old, ".type").ok_or(Status::Bad)?)?;
                    let mut target = Target::new(CONFIG, sid);
                    target.delta = self.record(grid, Some(sid), old, record, ctx)?;
                    plan.updates.push(target);
                }
                _ => return Err(Status::Bad),
            }
        } else {
            match op {
                [Json::Str(k)] if k == "save" => (),
                [Json::Str(k), Json::Str(name)] if k == "instance" && self.dnsmasq => {
                    plan.named(&self.rows, "dnsmasq", name)?
                }
                [Json::Str(k), Json::Str(name)]
                    if k == "tag" && self.visible(Grid::Tag) && !matched(&ctx.names, name) =>
                {
                    plan.named(&self.rows, "tag", name)?
                }
                [Json::Str(k), Json::Str(kind)] if k == "append" => {
                    let grid = Grid::parse(kind)
                        .filter(|g| g.inline() && self.visible(*g) && *g != Grid::Tag)
                        .ok_or(Status::Bad)?;
                    plan.append(grid.kind(), Json::Object(Vec::new()));
                }
                [Json::Str(k), Json::Str(id)] if k == "remove" => {
                    let (sid, row) = self.rows.find(id)?;
                    let ty = text(row, ".type").ok_or(Status::Bad)?;
                    let removable = if ty == "dnsmasq" {
                        self.dnsmasq && self.sections("dnsmasq").count() > 1
                    } else {
                        Grid::parse(ty).is_some_and(|g| self.visible(g))
                    };
                    if !removable {
                        return Err(Status::Bad);
                    }
                    plan.remove.push(sid)
                }
                _ => return Err(Status::Bad),
            }
            for (sid, old) in self.rows.iter() {
                if plan.remove.contains(&sid) {
                    continue;
                }
                let kind = text(old, ".type").ok_or(Status::Bad)?;
                let submitted = || form.get(sid).ok_or(Status::Bad);
                let mut target = Target::new(CONFIG, sid);
                target.delta = match kind {
                    "dnsmasq" if self.dnsmasq => server(kind, old, submitted()?, DNSMASQ.iter())?,
                    "odhcpd" if self.odhcpd => {
                        let fields = submitted()?;
                        if !self.can_set_main_dhcp(old) && text(fields, "maindhcp") == Some("1") {
                            return Err(Status::Bad);
                        }
                        server(kind, old, fields, ODHCPD.iter())?
                    }
                    _ => {
                        let Some(grid) =
                            Grid::parse(kind).filter(|g| g.inline() && self.visible(*g))
                        else {
                            continue;
                        };
                        self.record(grid, Some(sid), old, submitted()?, ctx)?
                    }
                };
                plan.updates.push(target)
            }
            shape(form, plan.updates.len())?;
        }
        plan.finish_order();
        Ok(plan)
    }
}
