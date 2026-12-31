//! On the status page, radio control rights belong to the wireless
//! status ACL, not to the index's separate reservation privilege.
use super::super::{patch::Target, rows::Journal, values};
use super::{
    Bus, Json, Outcome, Request, Rows, Session, State, Status, flag, input, package,
    state::Network, stations, string, text,
};
use crate::{bus::object, overview::fetch};

const INDEX: &str = "luci-mod-status-index-wifi";
const DEVICE_ROWS: &[&str] = &["wifi-device", "wifi-iface"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PushButton {
    Start,
    Cancel,
}

impl PushButton {
    fn enabled(features: &Json, net: &Network) -> bool {
        features.get("hostapd").is_some_and(|h| flag(h, "wps"))
            && text(net.cfg, "wps_pushbutton") == Some("1")
    }
    fn action(name: &str) -> Self {
        if name == "Active" {
            Self::Cancel
        } else {
            Self::Start
        }
    }
    fn method(self) -> &'static str {
        match self {
            Self::Start => "wps_start",
            Self::Cancel => "wps_cancel",
        }
    }
}

fn push_status(bus: &mut Bus, s: &Session, path: &str) -> Result<String, Status> {
    let response = s
        .invoke(bus, path, "wps_status", [])
        .map_err(Status::Ubus)?;
    let label = text(&response, "pbc_status").ok_or(Status::Unavailable)?;
    if !matches!(
        label,
        "Disabled" | "Active" | "Timed-out" | "Overlap" | "Unknown"
    ) {
        return Err(Status::Unavailable);
    }
    Ok(label.into())
}

fn list_action(cfg: &Json, addr: &str) -> Option<&'static str> {
    if !super::super::check::wireless::mac(addr) {
        return None;
    }
    if values(cfg, "maclist")
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(addr))
    {
        return None;
    }
    match text(cfg, "macfilter")? {
        "allow" => Some("Add to Whitelist"),
        "deny" => Some("Add to Blacklist"),
        _ => None,
    }
}

fn add_to_list<'a>(row: &Json, id: &'a str, addr: &str) -> Result<Journal<'a>, Status> {
    list_action(row, addr).ok_or(Status::Bad)?;
    let mut list: Vec<_> = values(row, "maclist").into_iter().map(string).collect();
    list.push(string(addr));
    let mut target = Target::new("wireless", id);
    target
        .delta
        .change("maclist", row.get("maclist"), Some(Json::Array(list)));
    let mut journal = Journal::new("wireless", vec![]);
    journal.updates.push(target);
    Ok(journal)
}

// req.action() has already checked the token and exact field count. The
// supplied identity is a section key, never the name of a bus object.
pub(crate) fn act(bus: &mut Bus, s: &Session, req: &Request) -> Result<Outcome, Status> {
    if !s.has(bus, "access-group", INDEX, "write") {
        return Err(Status::Forbidden);
    }
    let action = input(req, "radio")?;
    let Some([Json::Str(expected), Json::Str(sid), args @ ..]) = action.as_array() else {
        return Err(Status::Bad);
    };
    let _edit = crate::cgi::edit_lock()?;
    let wifi = Rows::new(package(bus, s, "wireless")?)?;
    if wifi.revision(DEVICE_ROWS) != *expected {
        return Err(Status::Bad);
    }
    let state = State::read(bus, s);
    let radios = state.radios(&wifi);
    let net = radios
        .iter()
        .flat_map(|r| &r.nets)
        .find(|n| n.id == sid)
        .ok_or(Status::Bad)?;
    match args {
        [Json::Str(method)] if matches!(method.as_str(), "wps_start" | "wps_cancel") => {
            let path = stations::object(net).ok_or(Status::Bad)?;
            let features = fetch(bus, s, "luci", "getFeatures");
            if !PushButton::enabled(&features, net) {
                return Err(Status::Bad);
            }
            let current = push_status(bus, s, &path)?;
            let next = PushButton::action(&current);
            if next.method() != method {
                return Err(Status::Bad);
            }
            s.invoke(bus, &path, next.method(), [])
                .map_err(Status::Ubus)?;
            Ok(Outcome::Link)
        }
        [Json::Str(method), Json::Str(mac)] if method == "disconnect" || method == "addlist" => {
            if !s.has(bus, "access-group", INDEX, "read") {
                return Err(Status::Forbidden);
            }
            let plan = if method == "addlist" {
                Some(add_to_list(net.cfg, net.id, mac)?.prepare_writable(bus, s)?)
            } else {
                None
            };
            // A list update requires eligibility and write permission
            // before disconnect. Only disconnect a current association.
            stations::disconnect(bus, s, net, mac)?;
            if let Some(change) = plan {
                change.stage(bus, s)?;
                Ok(Outcome::Journal)
            } else {
                Ok(Outcome::Link)
            }
        }
        _ => Err(Status::Bad),
    }
}

/// Expose only the action identifiers for the current wireless revision.
/// The POST handler rechecks permissions, association and WPS state.
pub(crate) fn actions(bus: &mut Bus, s: &Session) -> Json {
    if !s.has(bus, "access-group", INDEX, "write") {
        return Json::Null;
    }
    let Ok(wifi) = package(bus, s, "wireless").and_then(Rows::new) else {
        return Json::Null;
    };
    let state = State::read(bus, s);
    let features = fetch(bus, s, "luci", "getFeatures");
    let read = s.has(bus, "access-group", INDEX, "read");
    let revision = wifi.revision(DEVICE_ROWS);
    let mut controls = Vec::new();
    for radio in state.radios(&wifi) {
        for net in &radio.nets {
            let Some(path) = stations::object(net) else {
                continue;
            };
            let command = |method: &str, mac: Option<&str>| {
                let mut parts = vec![string(&revision), string(net.id), string(method)];
                if let Some(addr) = mac {
                    parts.push(string(addr));
                }
                string(Json::Array(parts).to_compact())
            };
            if PushButton::enabled(&features, net)
                && let Ok(status) = push_status(bus, s, &path)
            {
                let method = PushButton::action(&status).method();
                controls.push(object([
                    ("dev", string(net.ifname.as_ref())),
                    ("wps", command(method, None)),
                    ("active", Json::Bool(status == "Active")),
                ]));
            }
            if read && net.up && stations::supported(bus, &path) {
                for (entry, _) in stations::associated(bus, s, net) {
                    let Some(mac) = text(&entry, "mac") else {
                        continue;
                    };
                    let mode = list_action(net.cfg, mac);
                    controls.push(object([
                        ("dev", string(net.ifname.as_ref())),
                        ("mac", string(mac.to_ascii_lowercase())),
                        ("disconnect", command("disconnect", Some(mac))),
                        (
                            "list",
                            mode.map_or(Json::Null, |_| command("addlist", Some(mac))),
                        ),
                        ("allow", Json::Bool(mode == Some("Add to Whitelist"))),
                    ]));
                }
            }
        }
    }
    Json::Array(controls)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn list_deduplicates_folded_addresses_and_preserves_order() {
        let row = parse(r#"{"macfilter":"allow","maclist":["02:AB:00:00:00:01"]}"#).unwrap();
        assert_eq!(list_action(&row, "02:ab:00:00:00:01"), None);
        assert_eq!(list_action(&row, "ff:ff:ff:ff:ff:ff"), None);
        assert_eq!(
            list_action(&row, "02:ab:00:00:00:02"),
            Some("Add to Whitelist")
        );
        let plan = add_to_list(&row, "one", "02:ab:00:00:00:02").unwrap();
        assert_eq!(
            plan.updates[0].delta.set[0].1,
            parse(r#"["02:AB:00:00:00:01","02:ab:00:00:00:02"]"#).unwrap()
        );
        assert_eq!(list_action(&Json::Null, "02:ab:00:00:00:02"), None);
    }
    #[test]
    fn push_is_a_direction_not_a_toggle() {
        assert_eq!(PushButton::action("Active").method(), "wps_cancel");
        for name in ["Disabled", "Overlap", "Timed-out", "Unknown"] {
            assert_eq!(PushButton::action(name).method(), "wps_start");
        }
    }
}
