//! Only the interface device editor can add a device section. Attaching a
//! runtime link is distinct from modifying a configured but offline link.
use super::super::{
    check::device::{problem, visible},
    instances::shape,
    patch::Target,
    values,
};
use super::{
    Call, Edit, Json, Session, Status,
    devices::{self, Kind, Origin},
    escape,
    form::{self, Control, Form},
    profile::{self, Facts, Tab},
    string, text, vlans,
};
use std::{borrow::Cow, collections::BTreeSet};

struct Scope<'a> {
    configured: Option<&'a str>,
    row: Cow<'a, Json>,
    kind: Kind,
}

fn lookup<'a>(f: &Form<'a>, id: &str) -> Result<Scope<'a>, Status> {
    if id.is_empty() {
        return Ok(Scope {
            configured: None,
            row: Cow::Owned(Json::Null),
            kind: Kind::Plain,
        });
    }
    if id.starts_with("dev:") {
        let dev = devices::list(f.cfg, f.live)
            .into_iter()
            .find(|d| matches!(d.origin, Origin::Available) && d.id() == id)
            .ok_or(Status::Bad)?;
        let mut data = vec![("name".into(), string(dev.name))];
        if dev.kind != Kind::Plain {
            data.push(("type".into(), string(dev.kind.key())));
        }
        Ok(Scope {
            configured: None,
            row: Cow::Owned(Json::Object(data)),
            kind: dev.kind,
        })
    } else {
        let (sid, row) = f.cfg.network.find(id)?;
        if text(row, ".type") != Some("device") {
            return Err(Status::Bad);
        }
        Ok(Scope {
            configured: Some(sid),
            row: Cow::Borrowed(row),
            kind: Kind::of(text(row, "type")),
        })
    }
}

fn layout(f: &Form, scope: &Scope, facts: &Facts) -> Vec<(Tab, form::Field)> {
    let name = text(&scope.row, "name");
    let filtered = name.is_some_and(|n| vlans::entries(&f.cfg.network, n).next().is_some());
    profile::layout(f, &scope.row, name.is_none(), facts, filtered)
}

pub(super) fn modal(
    f: &Form,
    id: &str,
    bus: &mut impl Call,
    s: &Session,
) -> Result<String, Status> {
    let scope = lookup(f, id)?;
    let row = &scope.row;
    let facts = Facts::read(f, row, bus, s);
    let name = text(row, "name").unwrap_or_default();
    let header = if name.is_empty() {
        f.tr("Add device configuration")
    } else {
        format!("{}: {}", f.tr(scope.kind.label()), escape(name))
    };
    let sid = escape(id);
    let mut panels = Vec::new();
    let fields = layout(f, &scope, &facts);
    for (kind, tab, title) in Tab::ORDER {
        let mut body = String::new();
        for (_, field) in fields.iter().filter(|(view, _)| *view == kind) {
            f.render_field(&mut body, &sid, row, field);
        }
        if body.is_empty() {
            continue;
        }
        if kind == Tab::Bridge {
            super::vlan_table::render(f, &mut body, name, row);
        }
        panels.push((tab, title, body));
    }
    Ok(f.panel(&sid, &header, "device", &panels))
}

fn identity<'a>(f: &Form, scope: &Scope, data: &'a Json) -> Result<(&'a str, &'a str), Status> {
    let kind = text(data, "type").ok_or(Status::Bad)?;
    let key = if kind.is_empty() {
        "name_simple"
    } else {
        "name_complex"
    };
    let name = text(data, key).ok_or(Status::Bad)?;
    if problem(key, name).is_some() {
        return Err(Status::Bad);
    }
    if let Some(stored) = text(&scope.row, "name") {
        // A device saved with a now missing kernel module is still
        // editable. Do not retype it merely because the picker is empty.
        let omitted = match scope.kind {
            Kind::Vrf => !f.available.has("vrf") || !f.available.has("netifd_vrf"),
            Kind::Bond => !f.available.has("bonding"),
            Kind::Tunnel => true,
            _ => false,
        };
        if stored != name || kind != if omitted { "" } else { scope.kind.key() } {
            return Err(Status::Bad);
        }
    } else {
        if !kind.is_empty() && !matches!(f.live.links.device(name), Json::Null) {
            return Err(Status::Bad);
        }
        if f.cfg.network.iter().any(|(_, entry)| {
            text(entry, ".type") == Some("device") && text(entry, "name") == Some(name)
        }) {
            return Err(Status::Bad);
        }
    }
    Ok((kind, name))
}

pub(super) fn plan<'a>(
    f: &Form<'a>,
    id: &str,
    data: &Json,
    bus: &mut impl Call,
    s: &Session,
) -> Result<Edit<'a>, Status> {
    let scope = lookup(f, id)?;
    let facts = Facts::read(f, &scope.row, bus, s);
    let (kind, name) = identity(f, &scope, data)?;
    let mut edit = Edit::new();
    let mut target = Target::new("network", scope.configured.unwrap_or_default());
    let before = if scope.configured.is_some() {
        scope.row.as_ref()
    } else {
        &Json::Null
    };
    let mut expected = 0;
    let mut known = BTreeSet::new();
    let has_vlans = if kind == "bridge" {
        expected += 1;
        vlans::plan(&f.cfg.network, &mut edit, name, &scope.row, data)?
    } else {
        false
    };
    for (_, mut opt) in layout(f, &scope, &facts) {
        let key = opt.key;
        let uci = form::name(key);
        if !visible(key, |k| text(data, k)) {
            if !opt.immutable
                && matches!(
                    key,
                    "hello_time"
                        | "forward_delay"
                        | "max_age"
                        | "hash_max"
                        | "robustness"
                        | "query_interval"
                        | "query_response_interval"
                        | "last_member_interval"
                        | "mtu6"
                        | "dadtransmits"
                        | "ip6segmentrouting"
                        | "drop_unsolicited_na"
                        | "igmpversion"
                        | "mldversion"
                )
                && visible(key, |k| text(before, k))
            {
                target.delta.change(uci, before.get(uci), None);
            }
            continue;
        }
        expected += 1;
        if !known.insert(uci) {
            return Err(Status::Bad);
        }
        if key == "vlan_filtering" {
            opt.default = if has_vlans { "1" } else { "0" }.into();
        }
        if key == "multicast_querier" {
            opt.default = if text(data, "igmp_snooping") == Some("1") {
                "1"
            } else {
                "0"
            }
            .into();
        }
        let value = opt.parse_with(data, problem)?;
        let raw = text(data, key).unwrap_or_default();
        if opt.immutable {
            if matches!(key, "vid" | "ifname_single")
                && raw != text(&scope.row, uci).unwrap_or(&opt.default)
            {
                return Err(Status::Bad);
            }
            if scope.configured.is_some() {
                continue;
            }
        }
        if matches!(opt.kind, Control::Ports(_)) {
            let mut seen = BTreeSet::new();
            if values(data, key)
                .into_iter()
                .any(|n| n == name || !seen.insert(n))
            {
                return Err(Status::Bad);
            }
        }
        if key == "mtu"
            && let Some(limit) = facts.parent_mtu
            && raw.parse::<i64>().is_ok_and(|n| n > limit)
        {
            return Err(Status::Bad);
        }
        if matches!(key, "peer_name" | "ifname_single") && raw == name {
            return Err(Status::Bad);
        }
        target.delta.change(uci, before.get(uci), value);
    }
    shape(data, expected)?;
    if scope.configured.is_some() {
        edit.network.updates.push(target);
    } else {
        // The chip-independent device section precedes its VLANs in UCI.
        let network = &mut edit.network;
        network.append("device", Json::Object(target.delta.set));
        network.add.rotate_right(1);
    }
    Ok(edit)
}
