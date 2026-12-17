//! Read static ucitrack records in filename order. Affects edges now
//! publish service.event through this same ELF instead of spawning ubus
//! with a second parsed JSON document.

use crate::catalog::PROGRAM;
use crate::units::executable;
use crate::wire::{Registration, request};
use owrt_ubus::{
    BlobBuf,
    json::{self, Json},
};
use std::fs;
use std::io::{self, Error};
use std::path::Path;

fn name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

pub fn notify(config: &str) -> io::Result<()> {
    if !name(config) {
        return Err(Error::other("invalid config event"));
    }
    let mut b = BlobBuf::new();
    b.msg_string("type", "config.change");
    let data = b.msg_open_table("data");
    b.msg_string("package", config);
    b.msg_close(data);
    request("service", "event", &b)?;
    Ok(())
}

fn non_procd_enabled(path: &str) -> io::Result<bool> {
    let Some(unit) = path.strip_prefix("/etc/init.d/").filter(|s| name(s)) else {
        return Ok(false);
    };
    if !executable(path) {
        return Ok(false);
    }
    let text = fs::read_to_string(path)?;
    if text.contains("USE_PROCD=") {
        return Ok(false);
    }
    let mut found = false;
    for line in text.lines() {
        let (kind, n) = if let Some(n) = line.strip_prefix("START=") {
            ('S', n)
        } else if let Some(n) = line.strip_prefix("STOP=") {
            ('K', n)
        } else {
            continue;
        };
        if n.len() != 2 || !n.bytes().all(|c| c.is_ascii_digit()) {
            return Ok(false);
        }
        found = true;
        if !Path::new(&format!("/etc/rc.d/{kind}{n}{unit}")).is_symlink() {
            return Ok(false);
        }
    }
    Ok(found)
}

fn parse(r: &mut Registration, entry: &Json) -> io::Result<()> {
    let config = entry
        .get("config")
        .and_then(Json::as_str)
        .filter(|s| name(s))
        .ok_or_else(|| Error::other("invalid ucitrack package"))?;
    let mut add = |cmd: Vec<String>| r.trigger("config.change", Some(("package", config)), cmd);
    if let Some(unit) = entry.get("init").and_then(Json::as_str).filter(|s| name(s)) {
        let path = format!("/etc/init.d/{unit}");
        if non_procd_enabled(&path)? {
            add(vec![path, "reload".into()]);
        }
    }
    if let Some(command) = entry.get("exec").and_then(Json::as_str) {
        let words: Vec<_> = command
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect();
        if let Some(exe) = words.first() {
            if !exe.starts_with('/') || command.contains('\0') {
                return Err(Error::other("invalid ucitrack executable"));
            }
            if !exe.starts_with("/etc/init.d/") || non_procd_enabled(exe)? {
                add(words);
            }
        }
    }
    if let Some(items) = entry.get("affects").and_then(Json::as_array) {
        for affected in items {
            let key = affected
                .as_str()
                .filter(|s| name(s))
                .ok_or_else(|| Error::other("invalid ucitrack edge"))?;
            add(vec![PROGRAM.into(), "notify".into(), key.into()]);
        }
    }
    Ok(())
}

pub fn register(r: &mut Registration) -> io::Result<()> {
    let mut files = match fs::read_dir("/usr/share/ucitrack") {
        Ok(it) => it
            .map(|e| e.map(|v| v.path()))
            .collect::<io::Result<Vec<_>>>()?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    files.sort_unstable();
    for path in files {
        if path.extension().is_none_or(|s| s != "json") || !path.is_file() {
            continue;
        }
        let data = fs::read(path)?;
        let doc =
            json::parse_unique(&data).map_err(|_| Error::other("invalid ucitrack document"))?;
        parse(r, &doc)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::UNITS;
    #[test]
    fn config_edges_cannot_supply_extra_arguments() {
        let spec = *UNITS.iter().find(|u| u.name == "ucitrack").unwrap();
        let mut reg = Registration::new(spec, &spec.path(), false);
        for raw in [
            r#"{"config":"system","affects":["bad name"]}"#,
            r#"{"config":"../system"}"#,
            r#"{"config":"system","exec":"relative arg"}"#,
        ] {
            assert!(parse(&mut reg, &json::parse(raw).unwrap()).is_err());
        }
    }
}
