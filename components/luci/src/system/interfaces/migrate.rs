//! The modal is a gate: an old interface-style bridge is split first.
//! A subsequent read may expose an independent ifname migration.
use super::super::{patch::Target, rows::Journal, text};
use super::{Rows, Status};
use crate::bus::string;
use owrt_ubus::json::Json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Migration {
    Bridges,
    Names,
}

fn filled(row: &Json, key: &str) -> bool {
    !matches!(row.get(key), None | Some(Json::Null)) && text(row, key) != Some("")
}

fn bridge(row: &Json) -> bool {
    text(row, "type") == Some("bridge") && !filled(row, "ports") && filled(row, "ifname")
}

fn ports(row: &Json) -> Result<Json, Status> {
    let items = match row.get("ifname") {
        Some(Json::Str(value)) => value.split_whitespace().map(string).collect(),
        Some(Json::Array(list)) => list.clone(),
        _ => return Err(Status::Bad),
    };
    if items.is_empty() || items.iter().any(|v| v.as_str().is_none_or(str::is_empty)) {
        return Err(Status::Bad);
    }
    Ok(Json::Array(items))
}

impl Migration {
    pub(super) fn required(rows: &Rows) -> Option<Self> {
        let mut names = false;
        for (_, row) in rows.iter() {
            match text(row, ".type") {
                Some("interface") if bridge(row) => return Some(Self::Bridges),
                Some("device") => names |= bridge(row),
                Some("interface") => names |= !filled(row, "device") && filled(row, "ifname"),
                _ => {}
            }
        }
        names.then_some(Self::Names)
    }

    pub(super) fn plan(self, rows: &Rows) -> Result<Journal<'_>, Status> {
        if Self::required(rows) != Some(self) {
            return Err(Status::Bad);
        }
        let mut journal = Journal::new("network", Vec::new());
        for (id, row) in rows.iter() {
            let mut edit = Target::new("network", id);
            let values = &mut edit.delta.set;
            // uci.set of the empty string removes the old option in the
            // same request as its replacement. Do not delete before add.
            match (self, text(row, ".type")) {
                (Self::Bridges, Some("interface")) if bridge(row) => {
                    let name = format!("br-{id}");
                    if name.len() > 15
                        || rows.iter().any(|(_, r)| {
                            text(r, ".type") == Some("device") && text(r, "name") == Some(&name)
                        })
                    {
                        return Err(Status::Bad);
                    }
                    let mut fields = vec![
                        ("name".into(), string(&name)),
                        ("type".into(), string("bridge")),
                        ("ports".into(), ports(row)?),
                    ];
                    values.push(("type".into(), string("")));
                    values.push(("ifname".into(), string("")));
                    for key in ["mtu", "macaddr", "igmp_snooping"] {
                        if let Some(value) = row.get(key) {
                            fields.push((key.into(), value.clone()));
                            values.push((key.into(), string("")));
                        }
                    }
                    journal.append("device", Json::Object(fields));
                    values.push(("device".into(), string(name)));
                }
                (Self::Names, Some("device")) if bridge(row) => {
                    values.push(("ifname".into(), string("")));
                    values.push(("ports".into(), ports(row)?));
                }
                (Self::Names, Some("interface"))
                    if !filled(row, "device") && filled(row, "ifname") =>
                {
                    let value = row.get("ifname").ok_or(Status::Bad)?;
                    if !matches!(value,Json::Str(s) if !s.trim().is_empty())
                        && !matches!(value,Json::Array(items) if !items.is_empty() && items.iter().all(|v|v.as_str().is_some_and(|s|!s.is_empty())))
                    {
                        return Err(Status::Bad);
                    }
                    values.push(("ifname".into(), string("")));
                    values.push(("device".into(), value.clone()));
                }
                _ => continue,
            }
            journal.updates.push(edit);
        }
        Ok(journal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    fn sample(v: &str) -> Rows {
        Rows::new(parse(v).unwrap()).unwrap()
    }

    #[test]
    fn bridge_priority_and_port_order_preserve_hidden_options() {
        let rows = sample(
            r#"{
            "old":{".name":"old",".index":0,".type":"device","ifname":"eth0","type":"bridge"},
            "lan":{".name":"lan",".index":1,".type":"interface","type":"bridge","ifname":"eth2 eth1","mtu":"1400","opaque":"keep"},
            "wan":{".name":"wan",".index":2,".type":"interface","ifname":"eth3"}
        }"#,
        );
        assert_eq!(Migration::required(&rows), Some(Migration::Bridges));
        assert!(Migration::Names.plan(&rows).is_err());
        let journal = Migration::Bridges.plan(&rows).unwrap();
        assert_eq!(journal.add.len(), 1);
        assert_eq!(journal.updates.len(), 1);
        let device = &journal.add[0].values;
        assert_eq!(text(device, "name"), Some("br-lan"));
        assert_eq!(text(device, "mtu"), Some("1400"));
        assert_eq!(
            device.get("ports"),
            Some(&parse(r#"["eth2","eth1"]"#).unwrap())
        );
        assert!(device.get("opaque").is_none());
        let change = &journal.updates[0].delta;
        assert!(change.remove.is_empty());
        assert_eq!(
            change
                .set
                .iter()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>(),
            ["type", "ifname", "mtu", "device"]
        );
    }

    #[test]
    fn only_unmigrated_rows_and_no_duplicate_devices() {
        let rows = sample(
            r#"{
            "old":{".name":"old",".index":0,".type":"device","ifname":["eth2","eth0"],"type":"bridge"},
            "lan":{".name":"lan",".index":1,".type":"interface","ifname":"lo","device":"br-lan"},
            "wan":{".name":"wan",".index":2,".type":"interface","ifname":"eth3"}
        }"#,
        );
        let journal = Migration::Names.plan(&rows).unwrap();
        assert_eq!(journal.updates.len(), 2);
        assert!(journal.add.is_empty());
        let duplicate = sample(
            r#"{
            "old":{".name":"old",".index":0,".type":"device","name":"br-lan"},
            "lan":{".name":"lan",".index":1,".type":"interface","ifname":"eth1","type":"bridge"}
        }"#,
        );
        assert!(Migration::Bridges.plan(&duplicate).is_err());
    }
}
