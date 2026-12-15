//! The three policy grids write to the same firewall package. A request can
//! change only the section type selected by its route.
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
const SOURCE: &[Tab] = &[
    ("general", "General Settings", GENERAL),
    ("advanced", "Advanced Settings", ADVANCED),
    ("timed", "Time Restrictions", TIMED),
];

type Tab = (&'static str, &'static str, &'static [&'static str]);
const FORWARD: &[Tab] = &[
    (
        "general",
        "General Settings",
        &[
            "name",
            "family",
            "proto",
            "src",
            "src_dport",
            "dest",
            "dest_ip",
            "dest_port",
        ],
    ),
    (
        "advanced",
        "Advanced Settings",
        &[
            "ipset",
            "src_mac",
            "src_ip",
            "src_port",
            "src_dip",
            "reflection",
            "reflection_src",
            "reflection_zone",
            "helper",
            "mark",
            "limit",
            "limit_burst",
            "log",
            "log_limit",
        ],
    ),
];

const TRAFFIC: &[Tab] = &[
    (
        "general",
        "General Settings",
        &[
            "name",
            "proto",
            "src",
            "src_ip",
            "src_port",
            "dest",
            "dest_ip",
            "dest_port",
            "target",
            "set_mark",
            "set_xmark",
            "set_dscp",
            "set_helper",
        ],
    ),
    (
        "advanced",
        "Advanced Settings",
        &[
            "direction",
            "device",
            "family",
            "icmp_type",
            "ipset",
            "src_mac",
            "helper",
            "mark",
            "dscp",
            "limit",
            "limit_burst",
            "log",
            "log_limit",
        ],
    ),
    ("timed", "Time Restrictions", TIMED),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Source,
    Forward,
    Traffic,
}

impl Kind {
    fn section(self) -> &'static str {
        match self {
            Self::Source => "nat",
            Self::Forward => "redirect",
            Self::Traffic => "rule",
        }
    }
    fn default_proto(self) -> &'static str {
        match self {
            Self::Source => "all",
            Self::Forward | Self::Traffic => "tcp udp",
        }
    }
    fn tabs(self) -> &'static [Tab] {
        match self {
            Self::Source => SOURCE,
            Self::Forward => FORWARD,
            Self::Traffic => TRAFFIC,
        }
    }
    fn revision(self, rows: &Rows) -> String {
        rows.revision(match self {
            Self::Source => &["nat", "redirect", "zone"],
            Self::Forward => &["redirect", "zone", "ipset"],
            Self::Traffic => &["rule", "redirect", "zone", "ipset"],
        })
    }
    fn keys(self) -> impl Iterator<Item = &'static str> {
        self.tabs()
            .iter()
            .flat_map(|(_, _, keys)| keys.iter().copied())
    }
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

impl Kind {
    fn visible(self, row: &Json) -> bool {
        self != Self::Traffic || text(row, "target") != Some("SNAT")
    }
    fn dynamic(self, key: &str) -> bool {
        key == "src_mac" || self == Self::Traffic && matches!(key, "src_ip" | "dest_ip")
    }

    fn rows_of(self, rows: &Rows) -> impl Iterator<Item = (&str, &Json)> {
        rows.iter()
            .filter(move |(_, r)| text(r, ".type") == Some(self.section()) && self.visible(r))
    }

    fn current(self, row: &Json, key: &str) -> String {
        let value = text(row, key).unwrap_or_default();
        match key {
            "family" if self == Self::Traffic && !matches!(value, "ipv4" | "ipv6") => String::new(),
            "direction" => match value {
                "in" | "ingress" => "in",
                "out" | "egress" => "out",
                _ => "",
            }
            .into(),
            "target" if self == Self::Traffic => match value {
                "MARK" if text(row, "set_mark").is_some_and(|v| !v.is_empty()) => "MARK_SET",
                "MARK" => "MARK_XOR",
                "" => "ACCEPT",
                _ => value,
            }
            .into(),
            "family" => match value {
                "*" | "all" | "any" => "any",
                k if k == "inet" || k.contains('4') => "ipv4",
                k if k.contains('6') => "ipv6",
                _ => "",
            }
            .to_owned(),
            "proto" => {
                let mut list = values(row, key);
                if list.is_empty() {
                    return self.default_proto().into();
                }
                if matches!(list.as_slice(), ["all" | "any" | "*"]) {
                    return "all".into();
                }
                list.sort_unstable();
                list.join(" ")
            }
            "icmp_type" | "weekdays" | "monthdays" | "reflection_zone" => {
                values(row, key).join(" ")
            }
            "target" if value.is_empty() => "SNAT".into(),
            _ => value.to_owned(),
        }
    }

    fn projection(self, rows: &Rows) -> Json {
        Json::Object(
            self.rows_of(rows)
                .map(|(id, row)| {
                    let fields = self
                        .keys()
                        .filter_map(|key| {
                            if self.dynamic(key) {
                                let entries =
                                    values(row, key).into_iter().map(string).collect::<Vec<_>>();
                                return (!entries.is_empty())
                                    .then(|| (key.to_owned(), Json::Array(entries)));
                            }
                            let value = self.current(row, key);
                            (!value.is_empty()).then(|| (key.to_owned(), string(&value)))
                        })
                        .collect();
                    (id.to_owned(), Json::Object(fields))
                })
                .collect(),
        )
    }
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

fn known_helper(helpers: &Json, raw: &str) -> bool {
    let name = fw::positive(raw);
    helpers
        .get("result")
        .and_then(Json::as_array)
        .unwrap_or_default()
        .iter()
        .any(|h| text(h, "name") == Some(name))
}

impl Kind {
    fn detail(
        self,
        rows: &Rows,
        row: &Json,
        fields: &Json,
        helpers: impl FnOnce() -> Json,
    ) -> Result<Delta, Status> {
        if members(fields).len() != self.keys().count() {
            return Err(Status::Bad);
        }
        let get = |key| text(fields, key).ok_or(Status::Bad);
        let (proto, family, limit) = (get("proto")?, get("family")?, get("limit")?);
        if !matches!(family, "" | "ipv4" | "ipv6") && (self == Self::Traffic || family != "any") {
            return Err(Status::Bad);
        }
        let zones = zones(rows);
        let exists = |s: &str| zones.iter().any(|(key, _)| *key == s);
        let src = get("src")?;
        let source_valid = match self {
            Self::Traffic => matches!(src, "" | "*") || exists(src),
            Self::Source => {
                !src.is_empty() && (src == "*" || exists(src) || Some(src) == text(row, "src"))
            }
            Self::Forward => exists(src),
        };
        if !source_valid {
            return Err(Status::Bad);
        }
        if self != Self::Source {
            let helper = get("helper")?;
            let set = if self == Self::Traffic {
                get("set_helper")?
            } else {
                ""
            };
            if !helper.is_empty() || !set.is_empty() {
                let available = helpers();
                if !helper.is_empty() && !known_helper(&available, helper)
                    || !set.is_empty()
                        && (fw::positive(set) != set || !known_helper(&available, set))
                {
                    return Err(Status::Bad);
                }
            }
        }
        let mut delta = Delta::default();
        let mode = match self {
            Self::Traffic => {
                let dest = get("dest")?;
                let direction = get("direction")?;
                if !matches!(dest, "" | "*") && !exists(dest)
                    || !matches!(direction, "" | "in" | "out")
                {
                    return Err(Status::Bad);
                }
                let target = fw::Target::parse(get("target")?).ok_or(Status::Bad)?;
                if target == fw::Target::Helper && get("set_helper")?.is_empty() {
                    return Err(Status::Bad);
                }
                fw::Policy::Traffic {
                    target,
                    device: !direction.is_empty(),
                    log: get("log")? == "1",
                }
            }
            Self::Source => {
                let target = get("target")?;
                if !matches!(target, "ACCEPT" | "SNAT" | "MASQUERADE")
                    || fw::rewrite(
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
                fw::Policy::Source(target)
            }
            Self::Forward => {
                let dest = get("dest")?;
                if !dest.is_empty() && !exists(dest)
                    || fw::forward_address(family, get("dest_ip")?).is_some()
                {
                    return Err(Status::Bad);
                }
                if row == &Json::Null {
                    delta.change("target", None, Some(string("DNAT")));
                }
                fw::Policy::Forward {
                    reflection: get("reflection")? == "1",
                    log: get("log")? == "1",
                }
            }
        };
        for key in self.keys() {
            let old = row.get(key);
            if self.dynamic(key) {
                let list = fields
                    .get(key)
                    .and_then(Json::as_array)
                    .ok_or(Status::Bad)?;
                // The Traffic Rules widget accepts plain MACs only on
                // input. Preserve an existing inverted match on other edits.
                let previous = values(row, key);
                let mut seen = BTreeSet::new();
                for entry in list {
                    let s = entry.as_str().ok_or(Status::Bad)?;
                    if s.is_empty()
                        || s.chars().any(char::is_control)
                        || mode.check(key, s).is_some()
                        || self == Self::Traffic
                            && key == "src_mac"
                            && fw::rule_mac_error(s).is_some()
                            && !previous.contains(&s)
                        || !seen.insert(s)
                    {
                        return Err(Status::Bad);
                    }
                }
                if list.iter().filter_map(Json::as_str).ne(previous) {
                    delta.change(
                        key,
                        old,
                        (!list.is_empty()).then(|| Json::Array(list.to_vec())),
                    );
                }
                continue;
            }
            let raw = get(key)?;
            if raw.chars().any(char::is_control) {
                return Err(Status::Bad);
            }
            if !mode.visible(key, proto, limit) {
                if !raw.is_empty() {
                    return Err(Status::Bad);
                }
                delta.change(key, old, None);
                continue;
            }
            if mode.check(key, raw).is_some() {
                return Err(Status::Bad);
            }
            let new = match (key, raw) {
                ("target", "MARK_SET" | "MARK_XOR") => Some(string("MARK")),
                ("icmp_type", s) if !s.is_empty() => {
                    if !all_unique(s, |v| {
                        v.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'/' | b'_'))
                    }) {
                        return Err(Status::Bad);
                    }
                    if s == self.current(row, key) {
                        continue;
                    }
                    Some(Json::Array(s.split(' ').map(string).collect()))
                }
                ("proto", _) => {
                    let list = protocols(raw)?;
                    if raw == self.current(row, key) {
                        continue;
                    }
                    Some(list)
                }
                ("reflection", "1") | ("reflection_src", "internal") => None,
                ("reflection", "0") | ("reflection_src", "external") => Some(string(raw)),
                ("reflection" | "reflection_src", _) => return Err(Status::Bad),
                ("reflection_zone", s) if !s.is_empty() => {
                    if !all_unique(s, exists) {
                        return Err(Status::Bad);
                    }
                    Some(Json::Array(s.split(' ').map(string).collect()))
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
        self,
        req: &Request,
        bus: &mut impl Call,
        s: &Session,
        rows: &Rows,
        before: &str,
    ) -> Result<(), Status> {
        if before != self.revision(rows) {
            return Err(Status::Bad);
        }
        let command = input(req, "command")?;
        rows.plan_visible(
            CONFIG,
            &[self.section()],
            if self == Self::Traffic {
                Flag::ExplicitEnabled
            } else {
                Flag::Enabled
            },
            &command,
            |row| self.visible(row),
            |_, row, v| {
                self.detail(rows, row, v, || {
                    fetch(bus, s, "luci", "getConntrackHelpers")
                })
            },
        )?
        .stage(bus, s)
    }

    pub(super) fn view(
        self,
        p: &Page,
        bus: &mut impl Call,
        s: &Session,
        rows: &Rows,
        write: bool,
    ) -> String {
        let network = Network::links(bus, s);
        let hosts = fetch(bus, s, "luci-rpc", "getHostHints");
        let helpers = if self != Self::Source {
            fetch(bus, s, "luci", "getConntrackHelpers")
        } else {
            Json::Null
        };
        render::Form {
            kind: self,
            p,
            rows,
            links: &network,
            hosts: &hosts,
            helpers: &helpers,
            disabled: if write { "" } else { " disabled" },
        }
        .view(&s.token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse_unique;
    fn fixture() -> Rows {
        Rows::new(parse_unique(br#"{"z":{".name":"z",".index":0,".type":"zone","name":"edge"},"row":{".name":"row",".type":"nat",".index":1,"name":"X","vendor":"private","target":"SNAT","src":"edge","proto":"tcp","snat_port":"2400"}}"#).unwrap()).unwrap()
    }
    #[test]
    fn traffic_journal_rejects_filtered_rows_even_as_drop_anchors() {
        let rows=Rows::new(parse_unique(br#"{"a":{".name":"a",".index":0,".type":"rule","target":"MARK","set_mark":"0xff"},"old":{".name":"old",".index":1,".type":"rule","target":"SNAT","name":"private"}}"#).unwrap()).unwrap();
        let k = Kind::Traffic;
        let view = k.projection(&rows);
        assert!(view.get("old").is_none());
        assert_eq!(text(view.get("a").unwrap(), "target"), Some("MARK_SET"));
        let plan = |raw: &str| {
            let command = parse_unique(raw.as_bytes()).unwrap();
            rows.plan_visible(
                CONFIG,
                &["rule"],
                Flag::ExplicitEnabled,
                &command,
                |row| k.visible(row),
                |_, _, _| unreachable!(),
            )
        };
        assert!(plan(r#"[[],{"a":true},["save"]]"#).is_ok());
        for command in [
            r#"[[],{"a":true,"old":true},["save"]]"#,
            r#"[[],{"a":true},["clone","old"]]"#,
            r#"[[],{"a":false},["remove","old"]]"#,
            r#"[[],null,["edit","old",{}]]"#,
            r#"[[["old","a",true]],{"a":true},["save"]]"#,
            r#"[[["a","old",false]],{"a":true},["save"]]"#,
        ] {
            assert!(plan(command).is_err(), "{command}");
        }
    }

    #[test]
    fn a_forward_owns_only_the_redirect_fields() {
        let rows = fixture();
        let kind = Kind::Forward;
        let sample = |name: &str, value: Json| {
            Json::Object(
                kind.keys()
                    .map(|k| {
                        let field = if k == name {
                            value.clone()
                        } else {
                            match k {
                                "src_mac" => Json::Array(Vec::new()),
                                "proto" => string("tcp udp"),
                                "src" => string("edge"),
                                "src_dport" => string("8000"),
                                "reflection" => string("1"),
                                "reflection_src" => string("internal"),
                                "log" => string("0"),
                                _ => string(""),
                            }
                        };
                        (k.to_owned(), field)
                    })
                    .collect(),
            )
        };
        let build = |k, v| {
            kind.detail(&rows, &Json::Null, &sample(k, v), || {
                parse_unique(br#"{"result":[{"name":"ftp"}]}"#).unwrap()
            })
        };
        let new = build("helper", string("!ftp")).unwrap();
        assert_eq!(Json::Object(new.set).get("target"), Some(&string("DNAT")));
        for (k, v) in [
            ("helper", "missing"),
            ("src", "*"),
            ("dest", "missing"),
            ("reflection_src", "other"),
            ("reflection", "0"),
            ("reflection_zone", "edge edge"),
            ("log_limit", "1/hour"),
            ("src_dport", ""),
            ("src_dport", "70000"),
            ("dest_port", "!234"),
            ("proto", "icmp"),
        ] {
            assert!(build(k, string(v)).is_err(), "{k} {v}");
        }
        let mac = string("02:00:00:00:00:01");
        assert!(build("src_mac", Json::Array(vec![mac.clone()])).is_ok());
        assert!(build("src_mac", Json::Array(vec![mac.clone(), mac])).is_err());
    }

    #[test]
    fn restrict_targets_and_inactive_fields() {
        let rows = fixture();
        let row = rows.find("row").unwrap().1;
        let sample = |k: &str, v: &str| {
            Json::Object(
                Kind::Source
                    .keys()
                    .map(|name| {
                        (
                            name.to_owned(),
                            string(&if name == k {
                                v.into()
                            } else if matches!(name, "log" | "utc_time") {
                                "0".into()
                            } else {
                                Kind::Source.current(row, name)
                            }),
                        )
                    })
                    .collect(),
            )
        };
        let test = |k, v| Kind::Source.detail(&rows, row, &sample(k, v), || unreachable!());
        let delta = test("name", "ok").unwrap();
        assert_eq!(delta.set, vec![("name".to_owned(), string("ok"))]);
        assert!(delta.remove.is_empty());
        assert!(
            !Kind::Source
                .projection(&rows)
                .to_compact()
                .contains("private")
        );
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
            assert!(test(k, v).is_err(), "{k} {v}");
        }
    }
}
