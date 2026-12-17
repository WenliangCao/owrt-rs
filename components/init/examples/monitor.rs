//! Compare two *synthetic* guest monitor transcripts. Never print raw
//! arguments: even service configuration can contain private paths.
//! Exact order matters. Only the two documented substitutions are legal.

#![forbid(unsafe_code)]

use owrt_ubus::json::{self, Json};
use std::io::{self, Error};
use std::path::Path;

const HOOK: &str = "/usr/sbin/ntpd-hotplug";

fn invalid() -> Error {
    Error::other("unexpected monitor input or declaration")
}

fn member<'a>(item: &'a mut Json, key: &str) -> io::Result<&'a mut Json> {
    let Json::Object(fields) = item else {
        return Err(invalid());
    };
    fields
        .iter_mut()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
        .ok_or_else(invalid)
}

fn transform(cmd: &mut Json) -> io::Result<bool> {
    let Json::Array(command) = cmd else {
        return Err(invalid());
    };
    let [kind, program, call, object, action, data] = command.as_slice() else {
        return Ok(false);
    };
    if [kind, program, call, object, action].map(Json::as_str)
        != ["run_script", "ubus", "call", "service", "event"].map(Some)
    {
        return Ok(false);
    }
    let body = json::parse_unique(data.as_bytes().ok_or_else(invalid)?).map_err(|_| invalid())?;
    let package = body
        .get("data")
        .and_then(|d| d.get("package"))
        .and_then(Json::as_str)
        .ok_or_else(invalid)?;
    if package.is_empty()
        || !package
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        || data.as_str()
            != Some(
                format!(r#"{{"type":"config.change","data":{{"package":"{package}"}}}}"#).as_str(),
            )
    {
        return Err(invalid());
    }
    *command = ["run_script", "/usr/libexec/owrt-init", "notify", package]
        .map(|s| Json::Str(s.into()))
        .into();
    Ok(true)
}

fn translate(data: &mut Json) -> io::Result<bool> {
    let mut changed = false;
    match data.get("name").and_then(Json::as_str) {
        Some("sysntpd") => {
            let Json::Object(instances) = member(data, "instances")? else {
                return Err(invalid());
            };
            for (_, instance) in instances {
                let mount = member(member(instance, "jail")?, "mount")?;
                let expected=json::parse(r#"{"/usr/sbin/ntpd-hotplug":"0","/usr/share/libubox/jshn.sh":"0","/usr/bin/env":"0","/usr/bin/jshn":"0","/bin/ubus":"0"}"#).map_err(|_|invalid())?;
                if *mount != expected {
                    return Err(invalid());
                }
                *mount = Json::Object(vec![(HOOK.into(), Json::Str("0".into()))]);
                changed = true;
            }
        }
        Some("ucitrack") => {
            let Json::Array(triggers) = member(data, "triggers")? else {
                return Err(invalid());
            };
            for trigger in triggers {
                let Json::Array(parts) = trigger else {
                    return Err(invalid());
                };
                let Some(Json::Array(expr)) = parts.get_mut(1) else {
                    return Err(invalid());
                };
                changed |= transform(expr.last_mut().ok_or_else(invalid)?)?;
            }
        }
        _ => {}
    }
    Ok(changed)
}

fn extract(text: &str) -> io::Result<Vec<(String, Json)>> {
    let mut rows = vec![];
    for line in text.lines().filter(|s| s.starts_with("<- ")) {
        let Some((_, body)) = line.split_once("invoke: ") else {
            continue;
        };
        let msg = json::parse_unique(body.as_bytes()).map_err(|_| invalid())?;
        let method = msg
            .get("method")
            .and_then(Json::as_str)
            .ok_or_else(invalid)?;
        if matches!(method, "set" | "add" | "delete" | "signal") {
            let data = msg.get("data").ok_or_else(invalid)?;
            if data.get("name").and_then(Json::as_str).is_none() {
                return Err(invalid());
            }
            rows.push((method.to_owned(), data.clone()));
        }
    }
    Ok(rows)
}

fn check(count: usize, old: &str, new: &str) -> io::Result<usize> {
    let before = extract(old)?;
    let after = extract(new)?;
    if !matches!(count, 14 | 22 | 23) || before.len() != count || after.len() != count {
        return Err(invalid());
    }
    let mut edited_ntp = false;
    let mut edited_track = false;
    for (index, ((operation, mut expected), (actual, observed))) in
        before.into_iter().zip(after).enumerate()
    {
        if matches!(operation.as_str(), "set" | "add") && translate(&mut expected)? {
            match expected.get("name").and_then(Json::as_str) {
                Some("sysntpd") if !edited_ntp => edited_ntp = true,
                Some("ucitrack") if !edited_track => edited_track = true,
                _ => return Err(invalid()),
            }
        }
        if operation != actual || expected != observed {
            return Err(Error::other(format!("service request {index} differs")));
        }
    }
    if !edited_ntp || !edited_track {
        return Err(invalid());
    }
    Ok(count - 2)
}

fn main() -> io::Result<()> {
    let argv: Vec<_> = std::env::args_os().skip(1).collect();
    let [count, old, new] = argv.as_slice() else {
        return Err(Error::other(
            "usage: monitor EXPECTED_COUNT REFERENCE CANDIDATE",
        ));
    };
    let count = count
        .to_str()
        .and_then(|v| v.parse::<usize>().ok())
        .ok_or_else(invalid)?;
    let read = |path: &Path| {
        if path.metadata()?.len() > 4 * 1024 * 1024 {
            return Err(invalid());
        }
        std::fs::read_to_string(path)
    };
    let exact = check(count, &read(Path::new(old))?, &read(Path::new(new))?)?;
    println!(
        "{exact}/{count} identical; one paired NTP mount edit and one ucitrack command substitution"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unrelated_event_data_is_not_treated_as_an_equivalent_edge() {
        let mut extra=json::parse(r#"["run_script","ubus","call","service","event","{\"type\":\"config.change\",\"data\":{\"package\":\"dhcp\",\"other\":1}}"]"#).unwrap();
        assert!(transform(&mut extra).is_err());
        assert!(check(14, "", "").is_err());
    }
}
