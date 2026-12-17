//! A VLAN edit names every original row exactly once, including deleted
//! rows. A truncated table must not silently remove existing VLANs.
use super::super::{
    check::device::{Membership, problem},
    patch::Target,
    values,
};
use super::{Edit, Json, Rows, Status, string, text};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn entries<'a>(rows: &'a Rows, name: &str) -> impl Iterator<Item = (&'a str, &'a Json)> {
    rows.iter().filter(move |(_, row)| {
        text(row, ".type") == Some("bridge-vlan") && text(row, "device") == Some(name)
    })
}

pub(super) fn ports<'a>(rows: &'a Rows, name: &str, row: &'a Json) -> Vec<&'a str> {
    let mut names = values(row, "ports");
    for (_, vlan) in entries(rows, name) {
        names.extend(
            values(vlan, "ports")
                .into_iter()
                .map(|raw| raw.split_once(':').map_or(raw, |(name, _)| name)),
        );
    }
    names.sort_by(|a, b| crate::overview::natural(a, b));
    names.dedup();
    names
}

pub(super) fn membership(row: &Json, port: &str) -> Membership {
    for spec in values(row, "ports") {
        let (name, flags) = spec.split_once(':').unwrap_or((spec, ""));
        if name == port {
            let kind = if flags.contains('t') {
                Membership::Tagged
            } else {
                Membership::Untagged
            };
            return if flags.contains('*') {
                kind.toggle("*")
            } else {
                kind
            };
        }
    }
    Membership::Absent
}

struct PortMap<'a> {
    allowed: BTreeSet<&'a str>,
    primary: BTreeSet<&'a str>,
}

impl<'a> PortMap<'a> {
    fn parse(&mut self, cells: &'a Json) -> Result<Option<Json>, Status> {
        let mut used = BTreeSet::new();
        let mut ports = Vec::new();
        for value in cells.as_array().ok_or(Status::Bad)? {
            let [Json::Str(name), Json::Str(mode)] = value.as_array().ok_or(Status::Bad)? else {
                return Err(Status::Bad);
            };
            if !self.allowed.contains(name.as_str())
                || !used.insert(name)
                || problem("ifname_multi-bridge", name).is_some()
            {
                return Err(Status::Bad);
            }
            let member = Membership::parse(mode).ok_or(Status::Bad)?;
            if member.primary() && !self.primary.insert(name) {
                return Err(Status::Bad);
            }
            match member {
                Membership::Absent => continue,
                Membership::Untagged => ports.push(string(name)),
                _ => ports.push(string(format!("{name}:{}", member.key()))),
            }
        }
        if used.len() != self.allowed.len() {
            return Err(Status::Bad);
        }
        Ok((!ports.is_empty()).then_some(Json::Array(ports)))
    }
}

pub(super) fn plan<'a>(
    rows: &'a Rows,
    edit: &mut Edit<'a>,
    name: &str,
    row: &Json,
    form: &Json,
) -> Result<bool, Status> {
    let mut known = entries(rows, name).collect::<BTreeMap<_, _>>();
    let current = values(form, "ifname_multi-bridge");
    let mut allowed = current.iter().copied().collect::<BTreeSet<_>>();
    let original = values(row, "ports");
    if allowed.len() == original.len() && original.iter().all(|port| allowed.contains(port)) {
        allowed.extend(ports(rows, name, row));
    }
    let mut grid = PortMap {
        allowed,
        primary: BTreeSet::new(),
    };
    let mut ids = BTreeSet::new();
    let changes = form
        .get("_vlans")
        .and_then(Json::as_array)
        .ok_or(Status::Bad)?;
    for change in changes {
        let values = change.as_array().ok_or(Status::Bad)?;
        if let [Json::Str(id)] = values {
            let (id, _) = known.remove_entry(id.as_str()).ok_or(Status::Bad)?;
            edit.network.remove.push(id);
            continue;
        }
        let [Json::Str(sid), Json::Str(vid), Json::Bool(local), cells] = values else {
            return Err(Status::Bad);
        };
        if problem("vlan", vid).is_some()
            || !ids.insert(vid.parse::<u16>().map_err(|_| Status::Bad)?)
        {
            return Err(Status::Bad);
        }
        let (id, old) = if sid.is_empty() {
            ("", &Json::Null)
        } else {
            known.remove_entry(sid.as_str()).ok_or(Status::Bad)?
        };
        let mut target = Target::new("network", id);
        if id.is_empty() {
            target.delta.set.push(("device".into(), string(name)));
        }
        target
            .delta
            .change("vlan", old.get("vlan"), Some(string(vid)));
        target
            .delta
            .change("local", old.get("local"), (!local).then(|| string("0")));
        target
            .delta
            .change("ports", old.get("ports"), grid.parse(cells)?);
        if id.is_empty() {
            edit.network
                .append("bridge-vlan", Json::Object(target.delta.set));
        } else {
            edit.network.updates.push(target);
        }
    }
    if !known.is_empty() {
        return Err(Status::Bad);
    }
    Ok(!ids.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::object;

    fn pair(name: &str, mode: &str) -> Json {
        Json::Array(vec![string(name), string(mode)])
    }
    #[test]
    fn port_column_has_at_most_one_primary_vlan() {
        let first = Json::Array(vec![pair("a", "t*"), pair("b", "u")]);
        let second = Json::Array(vec![pair("a", "u*"), pair("b", "-")]);
        let mut map = PortMap {
            allowed: BTreeSet::from(["a", "b"]),
            primary: BTreeSet::new(),
        };
        let ports = map.parse(&first).unwrap().unwrap();
        assert_eq!(ports, Json::Array(vec![string("a:t*"), string("b")]));
        assert!(map.parse(&second).is_err());
        let row = object([("ports", ports)]);
        assert_eq!(membership(&row, "a"), Membership::TaggedPrimary);
        assert_eq!(membership(&row, "b"), Membership::Untagged);
        assert_eq!(membership(&row, "c"), Membership::Absent);
    }

    #[test]
    fn malformed_members_never_alias_a_valid_switch_port() {
        for entries in [
            vec![pair("a", "t")],
            vec![pair("a", "t"), pair("a", "-")],
            vec![pair("b:t", "u"), pair("a", "-")],
            vec![pair("a", "tu"), pair("b", "-")],
            vec![pair("b", "*"), pair("a", "-")],
        ] {
            let input = Json::Array(entries);
            let mut map = PortMap {
                allowed: BTreeSet::from(["a", "b"]),
                primary: BTreeSet::new(),
            };
            assert!(map.parse(&input).is_err());
        }
    }

    #[test]
    fn tombstones_are_scoped_unique_and_exhaustive() {
        use owrt_ubus::json::parse;
        let rows = Rows::new(
            parse(
                r#"{
            "v20":{".name":"v20",".index":0,".type":"bridge-vlan","device":"br0","vlan":"20"},
            "v30":{".name":"v30",".index":1,".type":"bridge-vlan","device":"br0","vlan":"30"},
            "v90":{".name":"v90",".index":2,".type":"bridge-vlan","device":"br1","vlan":"90"}
        }"#,
            )
            .unwrap(),
        )
        .unwrap();
        for invalid in [
            r#"{"_vlans":[["v20"]]}"#,
            r#"{"_vlans":[["v20"],["v90"]]}"#,
            r#"{"_vlans":[["v20"],["v30"],["v20"]]}"#,
            r#"{"_vlans":[["v20","32",true,[]],["v30","032",true,[]]]}"#,
            r#"{"_vlans":[["v20"],["v30","4095",true,[]]]}"#,
        ] {
            let form = parse(invalid).unwrap();
            assert!(plan(&rows, &mut Edit::new(), "br0", &Json::Null, &form).is_err());
        }
        let mut edit = Edit::new();
        let changes =
            parse(r#"{"_vlans":[["v30"],["v20","22",true,[]],["","4094",false,[]]]}"#).unwrap();
        assert!(plan(&rows, &mut edit, "br0", &Json::Null, &changes).unwrap());
        assert_eq!(edit.network.remove, ["v30"]);
        assert_eq!(edit.network.add.len(), 1);
        assert_eq!(edit.network.updates.len(), 1);
        let added = &edit.network.add[0].values;
        assert_eq!(text(added, "device"), Some("br0"));
        assert_eq!(text(added, "local"), Some("0"));
        assert_eq!(text(added, "vlan"), Some("4094"));
    }
}
