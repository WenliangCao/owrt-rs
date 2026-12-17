//! A legacy SNAT redirect and a NAT rule use different names for the
//! outbound zone and rewrite address. Keep ordered lists and extensions.
use super::super::{
    render::{actions, messages},
    rows::Journal,
};
use super::{CONFIG, Call, Json, Page, Rows, Session, Status, members, package, text};
use crate::page::escape;
use std::fmt::Write as _;

fn old(row: &Json) -> bool {
    text(row, ".type") == Some("redirect")
        && text(row, "target").is_some_and(|t| t.eq_ignore_ascii_case("SNAT"))
}

pub(super) fn needed(rows: &Rows) -> bool {
    rows.iter().any(|(_, row)| old(row))
}

pub(super) fn view(p: &Page, rows: &Rows, token: &str, write: bool) -> String {
    let mut out = format!(
        r#"<div id="view" data-migrate-snat data-token="{}" data-before="{}" data-messages="{}">"#,
        escape(token),
        rows.revision(&["redirect"]),
        messages(p)
    );
    actions(p, if write { "" } else { " disabled" }, &mut out);
    let _=write!(out,r#"<template><div class="modal snat-migration" role="dialog" aria-modal="true"><h4>{}</h4><p>{}</p><p>{}</p><div class="right"><button class="btn cbi-button-action important">{}</button></div></div></template></div>"#,
        p.t("Firewall configuration migration"),
        p.t("The existing firewall configuration needs to be changed for LuCI to function properly."),
        p.t("Upon pressing \"Continue\", \"redirect\" sections with target \"SNAT\" will be converted to \"nat\" sections and the firewall will be restarted to apply the updated configuration."),
        p.t("Continue")
    );
    out
}

fn convert(row: &Json) -> Json {
    let mut values: Vec<(String, Json)> = Vec::new();
    for (name, value) in members(row) {
        let key = match name.as_str() {
            "src" | "reflection" | "reflection_src" => continue,
            "dest" => "src",
            "src_dip" => "snat_ip",
            "src_dport" => "snat_port",
            k if k.starts_with('.') => continue,
            k => k,
        };
        // uci.set uses the final occurrence if a mapped key is also
        // present as an extension. Never serialize duplicate keys.
        if let Some((_, v)) = values.iter_mut().find(|(k, _)| k == key) {
            *v = value.clone();
        } else {
            values.push((key.to_owned(), value.clone()));
        }
    }
    Json::Object(values)
}

fn plan(rows: &Rows) -> Journal<'_> {
    let mut edits = Journal::new(CONFIG, Vec::new());
    for (id, row) in rows.iter().filter(|(_, r)| old(r)) {
        edits.remove.push(id);
        edits.append("nat", convert(row));
    }
    edits
}

// Compare the entire resulting package, not just the number of additions.
// rpcd assigns new ids to the appended sections and renumbers .index.
fn matches(before: &Rows, after: &Rows) -> bool {
    let mut actual = after.iter();
    for (id, prior) in before.iter().filter(|(_, r)| !old(r)) {
        let Some((next, row)) = actual.next() else {
            return false;
        };
        if next != id
            || members(row).len() != members(prior).len()
            || members(prior)
                .iter()
                .any(|(key, value)| key != ".index" && row.get(key) != Some(value))
        {
            return false;
        }
    }
    for (_, prior) in before.iter().filter(|(_, r)| old(r)) {
        let Some((_, row)) = actual.next() else {
            return false;
        };
        let expected = convert(prior);
        if text(row, ".type") != Some("nat")
            || members(row)
                .iter()
                .filter(|(k, _)| !k.starts_with('.'))
                .count()
                != members(&expected).len()
            || members(&expected)
                .iter()
                .any(|(k, v)| row.get(k) != Some(v))
        {
            return false;
        }
    }
    actual.next().is_none()
}

fn journal(bus: &mut impl Call, s: &Session, staged: bool) -> Result<(), Status> {
    let reply = s.invoke(bus, "uci", "changes", []).map_err(Status::Ubus)?;
    let Some(Json::Object(changes)) = reply.get("changes") else {
        return Err(Status::Unavailable);
    };
    match changes.as_slice() {
        [] if !staged => Ok(()),
        [(name, Json::Array(edits))] if staged && name == CONFIG && !edits.is_empty() => Ok(()),
        _ => Err(Status::Bad),
    }
}

pub(super) fn stage(bus: &mut impl Call, s: &Session, rows: &Rows) -> Result<(), Status> {
    if !s.permits(bus, "uci", "apply") {
        return Err(Status::Forbidden);
    }
    // The original Continue requests an unchecked apply of the *entire*
    // session. Never carry unrelated pending edits into this flow.
    journal(bus, s, false)?;
    plan(rows).stage(bus, s)?;
    let current = Rows::new(package(bus, s, CONFIG)?)?;
    if !matches(rows, &current) {
        return Err(Status::Unavailable);
    }
    journal(bus, s, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse_unique;
    fn rows(data: &str) -> Rows {
        Rows::new(parse_unique(data.as_bytes()).unwrap()).unwrap()
    }
    #[test]
    fn only_legacy_redirects_move_to_the_end() {
        let before = rows(
            r#"{
        "a":{".index":0,".name":"a",".type":"redirect","target":"snat","reflection":"1","src":"old","dest":"wan","src_dip":"192.0.2.1","proto":["tcp","udp"],"vendor":"test"},
        "b":{".index":1,".name":"b",".type":"redirect","target":"DNAT"},
        "c":{".index":2,".name":"c",".type":"redirect","target":"SNAT","reflection_src":"internal","src_dport":"1234"},
        "d":{".index":3,".name":"d",".type":"nat","target":"SNAT"}
        }"#,
        );
        let edits = plan(&before);
        assert!(needed(&before));
        assert_eq!(edits.remove, ["a", "c"]);
        assert_eq!(edits.add.len(), 2);
        let result = r#"{
        "b":{".index":0,".name":"b",".type":"redirect","target":"DNAT"},
        "d":{".index":1,".name":"d",".type":"nat","target":"SNAT"},
        "x":{".index":2,".name":"x",".type":"nat","target":"snat","src":"wan","snat_ip":"192.0.2.1","proto":["tcp","udp"],"vendor":"test"},
        "y":{".index":3,".name":"y",".type":"nat","target":"SNAT","snat_port":"1234"}
        }"#;
        assert!(matches(&before, &rows(result)));
        assert!(!needed(&rows(result)));
        for (from, to) in [
            ("wan", "lan"),
            ("DNAT", "ACCEPT"),
            ("test", "changed"),
            ("1234", "1235"),
            ("tcp", "icmp"),
            ("snat_port", "src_dport"),
        ] {
            assert!(!matches(&before, &rows(&result.replace(from, to))));
        }
    }
}
