//! Zone policy is a graph, not a row-local edit: renames and deletions
//! also affect references, while creating an interface is separately
//! authorized work in the network package.
pub(super) mod render;
use super::super::{
    Bindings,
    check::fw,
    flag, input,
    patch::{Delta, Target},
    rows::Journal,
};
use super::{
    CONFIG, Call, Json, Page, Request, Rows, Session, Status, members, summary::values, text,
};
use crate::{
    bus::string,
    overview::{fetch, natural},
};
use std::collections::BTreeSet;

// UCI section ids are alphanumeric with underscores. This reserved
// placeholder can never shadow a configured section in the row map.
const PENDING_DEFAULTS: &str = "@defaults";
const POLICIES: [&str; 3] = ["input", "output", "forward"];
const INLINE: [&str; 4] = ["input", "output", "forward", "masq"];
const GENERAL: [&str; 9] = [
    "name", "input", "output", "forward", "masq", "mtu_fix", "network", "out", "in",
];
const ADVANCED: [&str; 8] = [
    "device",
    "subnet",
    "masq6",
    "family",
    "masq_src",
    "masq_dest",
    "log",
    "log_limit",
];
const TRACKING: [&str; 3] = ["masq_allow_invalid", "auto_helper", "helper"];

fn keys() -> impl Iterator<Item = &'static str> {
    GENERAL.into_iter().chain(ADVANCED).chain(TRACKING)
}

pub(super) fn choices(rows: &Rows) -> Vec<(&str, &Json)> {
    let mut list = rows
        .iter()
        .filter(|(_, r)| text(r, ".type") == Some("zone"))
        .filter_map(|(_, r)| Some((text(r, "name")?, r)))
        .collect::<Vec<_>>();
    list.sort_unstable_by(|a, b| natural(a.0, b.0));
    list.dedup_by_key(|(name, _)| *name);
    list
}

fn typed<'a>(rows: &'a Rows, kind: &'static str) -> impl Iterator<Item = (&'a str, &'a Json)> {
    rows.iter()
        .filter(move |(_, row)| text(row, ".type") == Some(kind))
}

fn matched<'a>(rows: &'a Rows, id: &str) -> Result<(&'a str, &'a Json), Status> {
    let pair = rows.find(id)?;
    if text(pair.1, ".type") != Some("zone") {
        return Err(Status::Bad);
    }
    Ok(pair)
}

fn list<'a>(input: impl IntoIterator<Item = &'a str>) -> Json {
    Json::Array(input.into_iter().map(string).collect())
}

/// Only the LuCI fields from the three reference-bearing section types
/// participate in a rename. Do not rewrite arbitrary options named src.
fn references(row: &Json) -> bool {
    matches!(text(row, ".type"), Some("forwarding" | "redirect" | "rule"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Verdict {
    Drop,
    Reject,
    Accept,
}
impl Verdict {
    fn parse(value: &str) -> Result<Self, Status> {
        Ok(match value {
            "DROP" => Self::Drop,
            "REJECT" => Self::Reject,
            "ACCEPT" => Self::Accept,
            _ => return Err(Status::Bad),
        })
    }
    fn name(self) -> &'static str {
        match self {
            Self::Drop => "DROP",
            Self::Reject => "REJECT",
            Self::Accept => "ACCEPT",
        }
    }
    fn configured(row: &Json, k: &str) -> Self {
        let raw = text(row, k).unwrap_or_default().to_ascii_uppercase();
        [Self::Drop, Self::Reject, Self::Accept]
            .into_iter()
            .find(|policy| policy.name().starts_with(&raw))
            .unwrap_or(Self::Drop)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Flow {
    None,
    Software,
    Hardware,
}
impl Flow {
    fn from_row(row: &Json) -> Self {
        if text(row, "flow_offloading") != Some("1") {
            Self::None
        } else if text(row, "flow_offloading_hw") == Some("1") {
            Self::Hardware
        } else {
            Self::Software
        }
    }
    fn code(self) -> &'static str {
        match self {
            Self::None => "0",
            Self::Software => "1",
            Self::Hardware => "2",
        }
    }
    fn parse(s: &str) -> Result<Self, Status> {
        match s {
            "0" => Ok(Self::None),
            "1" => Ok(Self::Software),
            "2" => Ok(Self::Hardware),
            _ => Err(Status::Bad),
        }
    }
    fn change(self, row: &Json, delta: &mut Delta) {
        for (key, on) in [
            ("flow_offloading", self != Self::None),
            ("flow_offloading_hw", self == Self::Hardware),
        ] {
            delta.change(key, row.get(key), on.then(|| string("1")));
        }
    }
}

fn plain<'a>(fields: &'a Json, key: &str) -> Result<&'a str, Status> {
    text(fields, key)
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(Status::Bad)
}

fn checked(fields: &Json, key: &str) -> Result<bool, Status> {
    match plain(fields, key)? {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(Status::Bad),
    }
}

fn entries<'a>(fields: &'a Json, key: &str) -> Result<Vec<&'a str>, Status> {
    let list = fields
        .get(key)
        .and_then(Json::as_array)
        .ok_or(Status::Bad)?;
    let mut seen = BTreeSet::new();
    list.iter()
        .map(|value| {
            value
                .as_str()
                .filter(|s| {
                    !s.is_empty()
                        && !s.chars().any(char::is_control)
                        && seen.insert(*s)
                        && fw::zone_problem(key, s).is_none()
                })
                .ok_or(Status::Bad)
        })
        .collect()
}

fn enabled(row: &Json, key: &str) -> bool {
    match key {
        "auto_helper" => text(row, key) != Some("0"),
        "synflood_protect" => text(row, key).or_else(|| text(row, "syn_flood")) == Some("1"),
        _ => text(row, key) == Some("1"),
    }
}

struct Snapshot<'a> {
    rows: &'a Rows,
    bindings: Bindings,
    helpers: Json,
    offload: bool,
}
impl<'a> Snapshot<'a> {
    fn read(rows: &'a Rows, bus: &mut impl Call, s: &Session) -> Self {
        let features = fetch(bus, s, "luci", "getFeatures");
        Self {
            rows,
            bindings: Bindings::read(bus, s),
            helpers: fetch(bus, s, "luci", "getConntrackHelpers"),
            offload: flag(&features, "offloading"),
        }
    }
    fn revision(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(
            self.rows
                .revision(&["defaults", "zone", "forwarding", "rule", "redirect"]),
        );
        hash.update([u8::from(self.offload)]);
        for network in self
            .bindings
            .bindings()
            .map(|(name, _)| name)
            .collect::<BTreeSet<_>>()
        {
            hash.update(network);
            hash.update([0]);
        }
        crate::staging::hex(&hash.finalize())
    }
    fn defaults(&self) -> &Json {
        typed(self.rows, "defaults")
            .next()
            .map_or(&Json::Null, |(_, row)| row)
    }
    fn default_rows(&self) -> impl Iterator<Item = (&'a str, &'a Json)> {
        typed(self.rows, "defaults")
            .chain((*self.defaults() == Json::Null).then_some((PENDING_DEFAULTS, &Json::Null)))
    }
    fn helpers(&self) -> &[Json] {
        self.helpers
            .get("result")
            .and_then(Json::as_array)
            .unwrap_or_default()
    }
    fn partners<'b>(&'b self, row: &'b Json, outbound: bool) -> impl Iterator<Item = &'b str> {
        let name = text(row, "name");
        let (near, far) = if outbound {
            ("src", "dest")
        } else {
            ("dest", "src")
        };
        typed(self.rows, "forwarding").filter_map(move |(_, link)| {
            if name.is_some() && text(link, near) == name {
                text(link, far)
            } else {
                None
            }
        })
    }
    fn project(&self, row: &Json) -> Json {
        Json::Object(
            keys()
                .map(|key| {
                    let value = match key {
                        "input" | "output" | "forward" => {
                            string(text(row, key).unwrap_or_else(|| {
                                Verdict::configured(self.defaults(), key).name()
                            }))
                        }
                        "masq" | "masq6" | "mtu_fix" | "masq_allow_invalid" | "auto_helper" => {
                            string(if enabled(row, key) { "1" } else { "0" })
                        }
                        "network" | "device" | "subnet" | "masq_src" | "masq_dest" | "helper" => {
                            list(values(row, key))
                        }
                        "out" | "in" => list(self.partners(row, key == "out")),
                        "log" => {
                            let bits = text(row, key)
                                .and_then(|s| s.parse::<u32>().ok())
                                .unwrap_or_default();
                            list(
                                [(1, "filter"), (2, "mangle")]
                                    .into_iter()
                                    .filter_map(|(bit, name)| (bits & bit != 0).then_some(name)),
                            )
                        }
                        _ => string(text(row, key).unwrap_or_default()),
                    };
                    (key.to_owned(), value)
                })
                .collect(),
        )
    }
}

pub(super) fn view(p: &Page, bus: &mut impl Call, s: &Session, rows: &Rows, write: bool) -> String {
    render::view(p, &Snapshot::read(rows, bus, s), &s.token, write)
}

/// An edit can reference existing networks without a second package
/// write. A missing network is an explicit, named proto=none interface,
/// not a generic network mutation supplied by the browser.
struct Plan<'a> {
    firewall: Journal<'a>,
    create: Vec<String>,
}
impl<'a> Plan<'a> {
    fn new(rows: &'a Rows, moves: &Json) -> Result<Self, Status> {
        Ok(Self {
            firewall: Journal::new(CONFIG, rows.reorder(moves, &["zone"])?),
            create: Vec::new(),
        })
    }
    fn stage(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        let ready = self.firewall.prepare(bus, s)?;
        if !self.create.is_empty() {
            if !s.has(bus, "uci", "network", "write") || !s.permits(bus, "uci", "add") {
                return Err(Status::Forbidden);
            }
            // Never replace a section of another type, nor turn a failed
            // read into permission to create an interface over it.
            let network = super::super::package(bus, s, "network")?;
            if self.create.iter().any(|id| network.get(id).is_some()) {
                return Err(Status::Bad);
            }
            for name in self.create {
                let r = s
                    .invoke(
                        bus,
                        "uci",
                        "add",
                        [
                            ("config", string("network")),
                            ("type", string("interface")),
                            ("name", string(&name)),
                            (
                                "values",
                                Json::Object(vec![("proto".into(), string("none"))]),
                            ),
                        ],
                    )
                    .map_err(Status::Ubus)?;
                if text(&r, "section") != Some(&name) {
                    return Err(Status::Unavailable);
                }
            }
        }
        ready.stage(bus, s)
    }
}

fn patch_policy(row: &Json, fields: &Json, delta: &mut Delta) -> Result<(), Status> {
    for key in POLICIES {
        let policy = Verdict::parse(plain(fields, key)?)?;
        delta.change(key, row.get(key), Some(string(policy.name())));
    }
    Ok(())
}

fn patch_flag(row: &Json, fields: &Json, delta: &mut Delta, key: &str) -> Result<(), Status> {
    let on = checked(fields, key)?;
    let value = if key == "auto_helper" {
        (!on).then(|| string("0"))
    } else {
        on.then(|| string("1"))
    };
    delta.change(key, row.get(key), value);
    Ok(())
}

impl<'a> Snapshot<'a> {
    fn inline(&self, flags: &Json, plan: &mut Plan<'a>) -> Result<(), Status> {
        if !matches!(flags, Json::Object(_))
            || members(flags).len()
                != typed(self.rows, "zone").count() + self.default_rows().count()
        {
            return Err(Status::Bad);
        }
        for (id, row) in self.default_rows() {
            let fields = flags.get(id).ok_or(Status::Bad)?;
            if members(fields).len() != 5 + usize::from(self.offload) {
                return Err(Status::Bad);
            }
            let mut t = Target::new(CONFIG, id);
            let d = &mut t.delta;
            patch_policy(row, fields, d)?;
            for k in ["synflood_protect", "drop_invalid"] {
                if k == "synflood_protect" {
                    d.change("syn_flood", row.get("syn_flood"), None);
                }
                patch_flag(row, fields, d, k)?;
            }
            if self.offload {
                let flow = Flow::parse(plain(fields, "offloading_type")?)?;
                if flow != Flow::from_row(row) {
                    flow.change(row, d)
                }
            }
            if id == PENDING_DEFAULTS {
                plan.firewall.append("defaults", Json::Object(t.delta.set))
            } else {
                plan.firewall.updates.push(t);
            }
        }
        for (id, row) in typed(self.rows, "zone") {
            let fields = flags.get(id).ok_or(Status::Bad)?;
            if members(fields).len() != INLINE.len() {
                return Err(Status::Bad);
            }
            let mut t = Target::new(CONFIG, id);
            patch_policy(row, fields, &mut t.delta)?;
            patch_flag(row, fields, &mut t.delta, "masq")?;
            if !plan.firewall.remove.contains(&id) {
                plan.firewall.updates.push(t);
            }
        }
        Ok(())
    }

    fn remove(&self, raw: &str, plan: &mut Plan<'a>) -> Result<(), Status> {
        let (id, zone) = matched(self.rows, raw)?;
        plan.firewall.remove.push(id);
        if let Some(name) = text(zone, "name") {
            for (id, row) in self.rows.iter() {
                if references(row) && ["src", "dest"].iter().any(|k| text(row, k) == Some(name)) {
                    plan.firewall.remove.push(id);
                }
            }
        }
        Ok(())
    }

    fn connections(
        &self,
        row: &Json,
        fields: &Json,
        name: &str,
        plan: &mut Plan<'a>,
    ) -> Result<(), Status> {
        let old = text(row, "name");
        let out = entries(fields, "out")?;
        let incoming = entries(fields, "in")?;
        for partner in out.iter().chain(&incoming) {
            if *partner == name
                || Some(*partner) == old
                || !typed(self.rows, "zone").any(|(_, row)| text(row, "name") == Some(*partner))
            {
                return Err(Status::Bad);
            }
        }
        for (id, link) in self.rows.iter().filter(|(_, r)| references(r)) {
            let Some(previous) = old else { break };
            let mut t = Target::new(CONFIG, id);
            let mut remove = false;
            for (k, other, keep) in [("src", "dest", &out), ("dest", "src", &incoming)] {
                if text(link, k) != Some(previous) {
                    continue;
                }
                if text(link, ".type") == Some("forwarding")
                    && text(link, other).is_none_or(|v| !keep.contains(&v))
                {
                    remove = true;
                    break;
                }
                if previous != name {
                    t.delta.change(k, link.get(k), Some(string(name)))
                }
            }
            if remove {
                plan.firewall.remove.push(id)
            } else if !t.delta.set.is_empty() {
                plan.firewall.updates.push(t)
            }
        }
        for (outbound, wanted) in [(true, out), (false, incoming)] {
            for partner in wanted {
                if !self.partners(row, outbound).any(|p| p == partner) {
                    let (src, dest) = if outbound {
                        (name, partner)
                    } else {
                        (partner, name)
                    };
                    plan.firewall.append(
                        "forwarding",
                        Json::Object(vec![
                            ("src".into(), string(src)),
                            ("dest".into(), string(dest)),
                        ]),
                    );
                }
            }
        }
        Ok(())
    }
}

impl<'a> Snapshot<'a> {
    fn detail(&self, id: Option<&str>, fields: &Json, plan: &mut Plan<'a>) -> Result<(), Status> {
        if members(fields).len() != keys().count() {
            return Err(Status::Bad);
        }
        let current = id.map(|id| matched(self.rows, id)).transpose()?;
        let row = current.map_or(&Json::Null, |(_, row)| row);
        let name = plain(fields, "name")?;
        if fw::zone_problem("name", name).is_some()
            || typed(self.rows, "zone")
                .any(|(other, entry)| Some(other) != id && text(entry, "name") == Some(name))
        {
            return Err(Status::Bad);
        }
        let mut d = Delta::default();
        d.change("name", row.get("name"), Some(string(name)));
        patch_policy(row, fields, &mut d)?;
        for key in [
            "masq",
            "mtu_fix",
            "masq6",
            "masq_allow_invalid",
            "auto_helper",
        ] {
            patch_flag(row, fields, &mut d, key)?;
        }
        let family = plain(fields, "family")?;
        if !matches!(family, "" | "ipv4" | "ipv6") {
            return Err(Status::Bad);
        }
        d.change(
            "family",
            row.get("family"),
            (!family.is_empty()).then(|| string(family)),
        );
        let mut networks = entries(fields, "network")?;
        networks.sort_unstable();
        let mut prev = values(row, "network");
        prev.sort_unstable();
        if prev != networks {
            for &net in &networks {
                if net == "loopback" {
                    return Err(Status::Bad);
                }
                if !self.bindings.bindings().any(|(n, _)| n == net) {
                    plan.create.push(net.to_owned());
                }
            }
            d.change(
                "network",
                row.get("network"),
                (!networks.is_empty()).then(|| list(networks)),
            );
        }
        for key in ["device", "subnet", "masq_src", "masq_dest", "helper"] {
            let items = entries(fields, key)?;
            if key == "device"
                && items.iter().any(|s| {
                    s.len() > 15
                        || s.contains([':', '/', '%'])
                        || s.chars().any(char::is_whitespace)
                        || matches!(*s, "." | "..")
                })
            {
                return Err(Status::Bad);
            }
            if key == "helper"
                && !items.is_empty()
                && (checked(fields, "auto_helper")?
                    || items
                        .iter()
                        .any(|id| !self.helpers().iter().any(|h| text(h, "name") == Some(id))))
            {
                return Err(Status::Bad);
            }
            if items != values(row, key) {
                d.change(key, row.get(key), (!items.is_empty()).then(|| list(items)));
            }
        }
        let mut bits = 0_u8;
        for table in entries(fields, "log")? {
            bits |= match table {
                "filter" => 1,
                "mangle" => 2,
                _ => return Err(Status::Bad),
            };
        }
        let limit = plain(fields, "log_limit")?;
        if bits == 0 && !limit.is_empty() {
            return Err(Status::Bad);
        }
        d.change(
            "log",
            row.get("log"),
            (bits != 0).then(|| string(bits.to_string())),
        );
        d.change(
            "log_limit",
            row.get("log_limit"),
            (!limit.is_empty()).then(|| string(limit)),
        );
        match current {
            None => plan.firewall.append("zone", Json::Object(d.set)),
            Some((sid, _)) => {
                let mut target = Target::new(CONFIG, sid);
                target.delta = d;
                plan.firewall.updates.push(target);
            }
        }
        self.connections(row, fields, name, plan)
    }

    fn plan(&self, command: &Json) -> Result<Plan<'a>, Status> {
        let [moves, flags, action] = command.as_array().ok_or(Status::Bad)? else {
            return Err(Status::Bad);
        };
        let mut plan = Plan::new(self.rows, moves)?;
        if *flags == Json::Null && *self.defaults() == Json::Null {
            // LuCI materializes a missing defaults section in the first
            // modal save, but not during a read or a dismissed edit.
            plan.firewall.append("defaults", Json::Object(Vec::new()));
        }
        match action.as_array().ok_or(Status::Bad)? {
            [Json::Str(op), Json::Str(id), fields] if op == "edit" && *flags == Json::Null => {
                self.detail(Some(id), fields, &mut plan)?
            }
            [Json::Str(op), Json::Str(kind), fields]
                if op == "add" && kind == "zone" && *flags == Json::Null =>
            {
                self.detail(None, fields, &mut plan)?
            }
            [Json::Str(op)] if op == "save" => self.inline(flags, &mut plan)?,
            [Json::Str(op), Json::Str(id)] if op == "remove" => {
                self.remove(id, &mut plan)?;
                self.inline(flags, &mut plan)?;
            }
            _ => return Err(Status::Bad),
        }
        plan.firewall.finish_order();
        Ok(plan)
    }
}

pub(super) fn submit(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    rows: &Rows,
    before: &str,
) -> Result<(), Status> {
    let state = Snapshot::read(rows, bus, s);
    if state.revision() != before {
        return Err(Status::Bad);
    }
    state.plan(&input(req, "command")?)?.stage(bus, s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Rpc, object};
    use owrt_ubus::json::parse;

    fn session() -> Session {
        Session {
            id: "session".into(),
            token: "opaque".into(),
            acl: Json::Null,
        }
    }
    #[derive(Default)]
    struct Bus {
        denied: &'static str,
        writes: Vec<String>,
        conflict: bool,
    }
    impl Call for Bus {
        fn call(&mut self, object_name: &str, method: &str, args: Json) -> Rpc<Json> {
            assert_eq!(text(&args, "ubus_rpc_session"), Some("session"));
            if object_name == "session" {
                assert_eq!(method, "access");
                return Ok(object([(
                    "access",
                    Json::Bool(text(&args, "function") != Some(self.denied)),
                )]));
            }
            if object_name != "uci" {
                return Ok(Json::Null);
            }
            if method == "get" {
                let values = if self.conflict {
                    parse(r#"{"newnet":{".type":"device"}}"#).unwrap()
                } else {
                    Json::Object(Vec::new())
                };
                return Ok(object([("values", values)]));
            }
            let config = text(&args, "config").unwrap();
            self.writes.push(format!("{config}.{method}"));
            if config == "network" {
                assert_eq!(method, "add");
                assert_eq!(text(&args, "name"), Some("newnet"));
                assert_eq!(text(&args, "type"), Some("interface"));
                assert_eq!(
                    args.get("values"),
                    Some(&object([("proto", string("none"))]))
                );
                return Ok(object([("section", string("newnet"))]));
            }
            Ok(Json::Null)
        }
    }

    fn graph() -> Rows {
        Rows::new(parse(r#"{
            "general":{".index":8,".name":"general",".type":"defaults"},
            "a":{".index":0,".name":"a",".type":"zone","name":"aa","input":"DROP","output":"ACCEPT","forward":"DROP","custom":"untouched"},
            "b":{".index":1,".name":"b",".type":"zone","name":"bb"},
            "edge":{".index":2,".name":"edge",".type":"forwarding","src":"aa","dest":"bb"},
            "traffic":{".index":3,".name":"traffic",".type":"rule","src":"aa","dest":"aa"},
            "forward":{".index":4,".name":"forward",".type":"redirect","src":"bb","dest":"aa","reflection_zone":["aa"]},
            "other":{".index":5,".name":"other",".type":"include","src":"aa"}
        }"#).unwrap()).unwrap()
    }
    fn edit(state: &Snapshot, key: &str, v: Json) -> Json {
        let Json::Object(mut fields) = state.project(state.rows.find("a").unwrap().1) else {
            unreachable!()
        };
        fields.iter_mut().find(|(k, _)| k == key).unwrap().1 = v;
        Json::Array(vec![
            Json::Array(Vec::new()),
            Json::Null,
            Json::Array(vec![string("edit"), string("a"), Json::Object(fields)]),
        ])
    }

    #[test]
    fn only_known_edges_and_references_are_affected() {
        let rows = graph();
        let state = Snapshot::read(&rows, &mut Bus::default(), &session());
        let next = state.plan(&edit(&state, "name", string("inside"))).unwrap();
        assert_eq!(next.firewall.updates.len(), 4);
        let mut keys = next
            .firewall
            .updates
            .iter()
            .flat_map(|t| {
                t.delta.set.iter().map(|(key, value)| {
                    assert_eq!(value, &string("inside"));
                    key.as_str()
                })
            })
            .collect::<Vec<_>>();
        keys.sort_unstable();
        assert_eq!(keys, ["dest", "dest", "name", "src", "src"]);
        for name in ["bb", "b", "a/b", ""] {
            assert!(state.plan(&edit(&state, "name", string(name))).is_err());
        }
        let mut deletion = Plan::new(&rows, &Json::Array(Vec::new())).unwrap();
        state.remove("a", &mut deletion).unwrap();
        assert_eq!(
            deletion.firewall.remove,
            ["a", "edge", "traffic", "forward"]
        );
        assert!(state.remove("traffic", &mut deletion).is_err());
    }

    #[test]
    fn forwarding_directions_are_independent() {
        let rows = graph();
        let state = Snapshot::read(&rows, &mut Bus::default(), &session());
        let drop_link = state.plan(&edit(&state, "out", list([]))).unwrap();
        assert_eq!(drop_link.firewall.remove, ["edge"]);
        assert!(drop_link.firewall.add.is_empty());
        let add_link = state.plan(&edit(&state, "in", list(["bb"]))).unwrap();
        assert_eq!(add_link.firewall.add.len(), 1);
        assert!(add_link.firewall.remove.is_empty());
        for names in [vec!["aa"], vec!["missing"], vec!["bb", "bb"]] {
            assert!(state.plan(&edit(&state, "in", list(names))).is_err());
        }
    }

    #[test]
    fn network_creation_is_preflighted_against_both_packages() {
        let rows = graph();
        let state = Snapshot::read(&rows, &mut Bus::default(), &session());
        let cmd = edit(&state, "network", list(["newnet"]));
        for (denied, conflict) in [("add", false), ("set", false), ("write", false), ("", true)] {
            let mut bus = Bus {
                denied,
                conflict,
                ..Bus::default()
            };
            assert!(
                state
                    .plan(&cmd)
                    .unwrap()
                    .stage(&mut bus, &session())
                    .is_err()
            );
            assert!(bus.writes.is_empty());
        }
        let mut bus = Bus::default();
        state
            .plan(&cmd)
            .unwrap()
            .stage(&mut bus, &session())
            .unwrap();
        assert_eq!(bus.writes, ["network.add", "firewall.set"]);
    }

    #[test]
    fn offloading_requires_the_software_flag_and_clears_stale_hardware() {
        let hw = object([("flow_offloading_hw", string("1"))]);
        assert_eq!(Flow::from_row(&hw), Flow::None);
        let mut delta = Delta::default();
        Flow::Software.change(&hw, &mut delta);
        assert_eq!(delta.remove, [string("flow_offloading_hw")]);
        assert_eq!(delta.set, [("flow_offloading".into(), string("1"))]);
        assert!(Flow::parse("3").is_err());
    }
}
