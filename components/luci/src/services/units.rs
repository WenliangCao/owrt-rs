//! Only a listed instance can receive a service action. The startup
//! priority, not a running probe, determines membership on this page.
use crate::{
    bus::{Call, string},
    cgi::Status,
    session::Session,
};
use owrt_ubus::json::Json;

pub(super) struct Unit<'a> {
    pub name: &'a str,
    pub priority: u8,
    pub enabled: bool,
}

fn valid(name: &str) -> bool {
    !matches!(name, "" | ".")
        && !name.contains("..")
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

pub(super) fn list(reply: &Json) -> Vec<Unit<'_>> {
    let Json::Object(entries) = reply else {
        return Vec::new();
    };
    let mut units = entries
        .iter()
        .filter_map(|(name, row)| {
            let Json::Int(start @ 0..=99) = row.get("start")? else {
                return None;
            };
            let Json::Bool(enabled) = row.get("enabled")? else {
                return None;
            };
            valid(name).then_some(Unit {
                name,
                priority: *start as u8,
                enabled: *enabled,
            })
        })
        .collect::<Vec<_>>();
    // The original comparator never reports a negative number inside
    // a tie. Preserve rpcd order rather than alphabetizing equal priorities.
    units.sort_by_key(|u| u.priority);
    units
}

pub(super) fn read(bus: &mut impl Call, s: &Session, name: Option<&str>) -> Result<Json, Status> {
    let skip = ("skip_running_check", Json::Bool(true));
    let data = match name {
        Some(name) => s.invoke(bus, "rc", "list", [("name", string(name)), skip]),
        None => s.invoke(bus, "rc", "list", [skip]),
    }
    .map_err(Status::Ubus)?;
    if matches!(data, Json::Object(_)) {
        Ok(data)
    } else {
        Err(Status::Unavailable)
    }
}

fn state(bus: &mut impl Call, s: &Session, name: &str) -> Result<bool, Status> {
    let data = read(bus, s, Some(name))?;
    list(&data)
        .iter()
        .find(|unit| unit.name == name)
        .map(|unit| unit.enabled)
        .ok_or(Status::NotFound)
}

pub(super) fn act(
    bus: &mut impl Call,
    s: &Session,
    name: &str,
    action: &str,
) -> Result<(), Status> {
    if !valid(name) {
        return Err(Status::Bad);
    }
    let desired = match action {
        "enable" => Some(true),
        "disable" => Some(false),
        "start" | "restart" | "reload" | "stop" => None,
        _ => return Err(Status::Bad),
    };
    let enabled = state(bus, s, name)?;
    if desired == Some(enabled) {
        return Ok(());
    }
    s.invoke(
        bus,
        "rc",
        "init",
        [("name", string(name)), ("action", string(action))],
    )
    .map_err(Status::Ubus)?;
    // rc.init may return success even when its child failed. Only the
    // enable/disable controls have a state we can read back from rc.list.
    if let Some(want) = desired
        && state(bus, s, name)? != want
    {
        return Err(Status::Unavailable);
    }
    Ok(())
}
