//! procd logd instance plus optional file and remote subscribers. File
//! and remote indices count attempted sections (not created instances).

use crate::config::{Values, get, load};
use crate::wire::{Registration, Schema, strings};
use owrt_uci::Section;
use std::fs;
use std::io;
use std::path::Path;

const LOG: Schema = Schema {
    package: "system",
    section: "system",
    fields: &[
        "log_file:string",
        "log_size:uinteger",
        "log_hostname:string",
        "log_ip:host",
        "log_remote:bool:1",
        "log_port:port:514",
        "log_proto:or(\"tcp\", \"udp\"):udp",
        "log_trailer_null:bool:0",
        "log_prefix:string",
    ],
};
const DAEMON: Schema = Schema {
    package: "system",
    section: "system",
    fields: &["log_size:uinteger:0", "log_buffer_size:uinteger:0"],
};

fn size(values: Option<&Values>) -> &str {
    if let Some(v) = values {
        for key in ["log_buffer_size", "log_size"] {
            let count = v.get(key);
            if count.parse::<u64>().is_ok_and(|n| n > 0) {
                return count;
            }
        }
    }
    "64"
}

fn targets<'a>(file: &str, fstab: &'a [Section]) -> Vec<&'a str> {
    let mut matching: Vec<_> = fstab
        .iter()
        .filter(|s| s.ty == "mount")
        .map(|s| get(Some(s), "target", "").trim_end_matches('/'))
        .filter(|s| !s.is_empty() && Path::new(file).starts_with(s))
        .collect();
    matching.sort_unstable();
    matching.dedup();
    matching
}

pub fn register(r: &mut Registration, boot: bool) -> io::Result<()> {
    let sections = load("system")?;
    let system: Vec<_> = sections.iter().filter(|s| s.ty == "system").collect();
    if let Some(section) = system.last() {
        let v = DAEMON.values(Some(section));
        r.instance("logd", &["/sbin/logd", "-S", size(v.as_ref())], |b| {
            strings(b, "respawn", &["5", "1", "-1"])
        })?;
    }
    r.reload(&["system"]);
    r.validator(&LOG);
    let mut file = None;
    let mut remote = None;
    let count = system.len();
    let mut fstab = None;
    for (i, s) in system.into_iter().enumerate() {
        let Some(v) = LOG.values(Some(s)) else {
            // One failure per inhibited output (file and remote).
            println!("validation failed\nvalidation failed");
            continue;
        };
        let path = v.get("log_file");
        if !path.is_empty() {
            if fstab.is_none() {
                fstab = Some(load("fstab")?);
            }
            let mounts = targets(path, fstab.as_deref().unwrap_or_default());
            for target in &mounts {
                r.trigger(
                    "mount.add",
                    Some(("target", target)),
                    vec!["/etc/init.d/log".into(), "start".into()],
                );
            }
            if !boot || mounts.is_empty() || {
                let active = fs::read_to_string("/proc/mounts")?;
                mounts.iter().all(|target| {
                    active
                        .lines()
                        .any(|line| line.split_ascii_whitespace().nth(1) == Some(*target))
                })
            } {
                let entry = Path::new(path);
                if let Some(parent) = entry.parent() {
                    fs::create_dir_all(parent)?;
                }
                file = Some((i + 1, path.to_owned(), v.get("log_size").to_owned()));
            }
        }
        if v.get("log_remote") != "0" && !v.get("log_ip").is_empty() {
            remote = Some((count + i + 1, v));
        }
    }
    if let Some((id, file, size)) = file {
        let pid = format!("/var/run/logread.{id}.pid");
        let mut args = vec!["/sbin/logread", "-f", "-F", &file, "-p", &pid];
        if !size.is_empty() {
            args.extend(["-S", &size]);
        }
        r.instance("logfile", &args, |_| {})?;
    }
    if let Some((id, v)) = remote {
        let pid = format!("/var/run/logread.{id}.pid");
        let mut host = v.get("log_hostname");
        let hostname;
        if host.is_empty() {
            hostname = fs::read_to_string("/proc/sys/kernel/hostname")?;
            host = hostname.trim_end();
        }
        let mut args = vec![
            "/sbin/logread",
            "-f",
            "-h",
            host,
            "-r",
            v.get("log_ip"),
            v.get("log_port"),
            "-p",
            &pid,
        ];
        match v.get("log_proto") {
            "udp" => args.push("-u"),
            "tcp" if v.get("log_trailer_null") == "1" => args.push("-0"),
            _ => {}
        }
        let prefix = v.get("log_prefix");
        if !prefix.is_empty() {
            args.extend(["-P", prefix]);
        }
        r.instance("logremote", &args, |_| {})?;
    }
    Ok(())
}
