//! Source NAT edits use the installed fw4 fields. Hide inactive options
//! on GET only in the dialog; delete them only on a modal save.
mod render;
use super::super::{check::fw, input, patch::Delta, rows::Flag};
use super::{
    CONFIG, Call, Json, Page, Request, Rows, Session, Status, members, summary::values, text,
};
use crate::{
    bus::string,
    overview::{Network, fetch, natural},
};
use std::collections::BTreeSet;

const WEEK: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const TYPES: &[&str] = &["nat", "redirect", "zone"];
const GENERAL: &[&str] = &[
    "name",
    "family",
    "proto",
    "src",
    "src_ip",
    "src_port",
    "dest_ip",
    "dest_port",
    "target",
    "snat_ip",
    "snat_port",
];
const ADVANCED: &[&str] = &["device", "mark", "limit", "limit_burst", "log"];
const TIMED: &[&str] = &[
    "weekdays",
    "monthdays",
    "start_time",
    "stop_time",
    "start_date",
    "stop_date",
    "utc_time",
];
const TABS: [(&str, &str, &[&str]); 3] = [
    ("general", "General Settings", GENERAL),
    ("advanced", "Advanced Settings", ADVANCED),
    ("timed", "Time Restrictions", TIMED),
];

fn keys() -> impl Iterator<Item = &'static str> {
    TABS.iter().flat_map(|(_, _, keys)| keys.iter().copied())
}

fn zones(rows: &Rows) -> Vec<(&str, &Json)> {
    let mut list = rows
        .iter()
        .filter(|(_, r)| text(r, ".type") == Some("zone"))
        .filter_map(|(_, r)| Some((text(r, "name")?, r)))
        .collect::<Vec<_>>();
    list.sort_unstable_by(|a, b| natural(a.0, b.0));
    list.dedup_by_key(|(name, _)| *name);
    list
}

fn rows_of(rows: &Rows) -> impl Iterator<Item = (&str, &Json)> {
    rows.iter().filter(|(_, r)| text(r, ".type") == Some("nat"))
}

fn current(row: &Json, key: &str) -> String {
    let value = text(row, key).unwrap_or_default();
    match key {
        "family" => match value {
            "*" | "all" | "any" => "any",
            k if k == "inet" || k.contains('4') => "ipv4",
            k if k.contains('6') => "ipv6",
            _ => "",
        }
        .to_owned(),
        "proto" => {
            let mut list = values(row, key);
            if list.is_empty() || matches!(list.as_slice(), ["all" | "any" | "*"]) {
                return "all".into();
            }
            list.sort_unstable();
            list.join(" ")
        }
        "weekdays" | "monthdays" => values(row, key).join(" "),
        "target" if value.is_empty() => "SNAT".into(),
        _ => value.to_owned(),
    }
}

fn projection(rows: &Rows) -> Json {
    Json::Object(
        rows_of(rows)
            .map(|(id, row)| {
                let fields = keys()
                    .filter_map(|key| {
                        let value = current(row, key);
                        (!value.is_empty()).then(|| (key.to_owned(), string(&value)))
                    })
                    .collect();
                (id.to_owned(), Json::Object(fields))
            })
            .collect(),
    )
}

fn all_unique(s: &str, valid: impl Fn(&str) -> bool) -> bool {
    let mut seen = BTreeSet::new();
    s.split(' ')
        .all(|key| !key.is_empty() && seen.insert(key) && valid(key))
}

fn protocols(s: &str) -> Result<Json, Status> {
    if !all_unique(s, |key| fw::protocol(key).is_some())
        || s != "all" && s.split(' ').any(|key| key == "all")
    {
        return Err(Status::Bad);
    }
    Ok(Json::Array(s.split(' ').map(string).collect()))
}

fn detail(rows: &Rows, row: &Json, fields: &Json) -> Result<Delta, Status> {
    if members(fields).len() != keys().count() {
        return Err(Status::Bad);
    }
    let get = |key| text(fields, key).ok_or(Status::Bad);
    let (proto, target, family, limit) =
        (get("proto")?, get("target")?, get("family")?, get("limit")?);
    if !matches!(target, "ACCEPT" | "SNAT" | "MASQUERADE")
        || !matches!(family, "" | "ipv4" | "ipv6" | "any")
    {
        return Err(Status::Bad);
    }
    let src = get("src")?;
    if src.is_empty()
        || src != "*"
            && Some(src) != text(row, "src")
            && !zones(rows).iter().any(|(key, _)| *key == src)
    {
        return Err(Status::Bad);
    }
    if fw::rewrite(
        family,
        get("src_ip")?,
        get("dest_ip")?,
        get("snat_ip")?,
        target == "SNAT" && get("snat_port")?.is_empty(),
    )
    .is_some()
    {
        return Err(Status::Bad);
    }
    let mut delta = Delta::default();
    for key in keys() {
        let raw = get(key)?;
        if raw.chars().any(char::is_control)
            || fw::invalid(key, raw).is_some()
            || !raw.is_empty() && !fw::visible(key, proto, target, limit)
        {
            return Err(Status::Bad);
        }
        let old = row.get(key);
        let new = match (key, raw) {
            ("proto", _) => {
                let list = protocols(raw)?;
                if raw == current(row, key) && old.is_some() {
                    continue;
                }
                Some(list)
            }
            ("log" | "utc_time", "0") => None,
            ("log" | "utc_time", "1") => Some(string(raw)),
            ("log" | "utc_time", _) => return Err(Status::Bad),
            (_, "") => None,
            ("device", _)
                if raw.len() > 15
                    || raw.contains(['/', ':'])
                    || raw.chars().any(char::is_whitespace) =>
            {
                return Err(Status::Bad);
            }
            ("weekdays", _) if !all_unique(raw, |day| WEEK.contains(&day)) => {
                return Err(Status::Bad);
            }
            ("monthdays", _)
                if !all_unique(raw, |day| {
                    day.parse::<u8>()
                        .is_ok_and(|n| (1..=31).contains(&n) && day == n.to_string())
                }) =>
            {
                return Err(Status::Bad);
            }
            _ => Some(string(raw)),
        };
        delta.change(key, old, new);
    }
    Ok(delta)
}

pub(super) fn submit(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    rows: &Rows,
    before: &str,
) -> Result<(), Status> {
    if before != rows.revision(TYPES) {
        return Err(Status::Bad);
    }
    let command = input(req, "command")?;
    rows.plan(CONFIG, &["nat"], Flag::Enabled, &command, |_, row, v| {
        detail(rows, row, v)
    })?
    .stage(bus, s)
}

pub(super) fn view(p: &Page, bus: &mut impl Call, s: &Session, rows: &Rows, write: bool) -> String {
    let network = Network::links(bus, s);
    let hosts = fetch(bus, s, "luci-rpc", "getHostHints");
    render::view(p, rows, &network, &hosts, s.token.as_str(), write)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse_unique;
    fn fixture() -> Rows {
        Rows::new(parse_unique(br#"{"z":{".name":"z",".index":0,".type":"zone","name":"edge"},"row":{".name":"row",".type":"nat",".index":1,"name":"X","vendor":"private","target":"SNAT","src":"edge","proto":"tcp","snat_port":"2400"}}"#).unwrap()).unwrap()
    }
    #[test]
    fn restrict_targets_and_inactive_fields() {
        let rows = fixture();
        let row = rows.find("row").unwrap().1;
        let sample = |k: &str, v: &str| {
            Json::Object(
                keys()
                    .map(|name| {
                        (
                            name.to_owned(),
                            string(&if name == k {
                                v.into()
                            } else if matches!(name, "log" | "utc_time") {
                                "0".into()
                            } else {
                                current(row, name)
                            }),
                        )
                    })
                    .collect(),
            )
        };
        let delta = detail(&rows, row, &sample("name", "ok")).unwrap();
        assert_eq!(delta.set, vec![("name".to_owned(), string("ok"))]);
        assert!(delta.remove.is_empty());
        assert!(!projection(&rows).to_compact().contains("private"));
        for (k, v) in [
            ("src", "other"),
            ("snat_port", ""),
            ("snat_port", "70-1"),
            ("proto", "all"),
            ("proto", "tcp all"),
            ("proto", "tcp tcp"),
            ("target", "OTHER"),
            ("device", "a b"),
            ("monthdays", "1 32"),
            ("weekdays", "Sun Sun"),
            ("limit_burst", "5"),
            ("name", "a\nb"),
        ] {
            assert!(detail(&rows, row, &sample(k, v)).is_err(), "{k} {v}");
        }
    }
}
