//! NTP service and its jailed hotplug applet. Pass environment entries as
//! blob strings, never as shell source. Static /usr/sbin/ntpd-hotplug is a
//! second hardlink to the same executable; no jshn or env in the jail.

use crate::config::{enabled, get, load, respawn};
use crate::units::executable;
use crate::wire::{Registration, Schema, request, strings};
use owrt_ubus::{BlobBuf, json::Json};
use owrt_uci::{OptionValue, Section};
use std::io::{self, Error};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub const HOOK: &str = "/usr/sbin/ntpd-hotplug";
const CAPS: &str = "/etc/capabilities/ntpd.json";
const NTP: Schema = Schema {
    package: "system",
    section: "timeserver",
    fields: &[
        "dhcp_interface:list(string)",
        "enable_server:bool:0",
        "enabled:bool:1",
        "interface:string",
        "server:list(host)",
        "use_dhcp:bool:1",
    ],
};

pub fn hotplug(action: &str) -> io::Result<()> {
    let mut args = BlobBuf::new();
    let env = args.msg_open_array("env");
    args.msg_string("", &format!("ACTION={action}"));
    for (key, value) in std::env::vars_os() {
        if key == "ACTION" {
            continue;
        }
        let mut row = key;
        row.push("=");
        row.push(value);
        args.msg_string_bytes("", row.as_encoded_bytes());
    }
    args.msg_close(env);
    request("hotplug.ntp", "call", &args)?;
    Ok(())
}

fn devices(section: Option<&Section>) -> Vec<&str> {
    let Some(s) = section else { return vec![] };
    let Some(at) = s.find_option("dhcp_interface") else {
        return vec![];
    };
    let v = match &s.options[at].value {
        OptionValue::Str(v) => std::slice::from_ref(v),
        OptionValue::List(list) => list,
    };
    v.iter()
        .filter_map(|s| std::str::from_utf8(s).ok())
        .flat_map(str::split_ascii_whitespace)
        .collect()
}

fn merge_peers<'a>(peers: &mut Vec<&'a str>, filter: &[&str], rows: &'a [Json]) {
    for row in rows {
        let iface = row
            .get("interface")
            .and_then(Json::as_str)
            .unwrap_or_default();
        if !filter.is_empty() && !filter.contains(&iface) {
            continue;
        }
        let Some(data) = row.get("data").and_then(|v| v.get("ntpserver")) else {
            continue;
        };
        let values = data
            .as_array()
            .unwrap_or_else(|| std::slice::from_ref(data));
        for server in values
            .iter()
            .filter_map(Json::as_str)
            .flat_map(str::split_ascii_whitespace)
        {
            if !server.contains('\0') && !peers.contains(&server) {
                peers.push(server);
            }
        }
    }
}

pub fn register(r: &mut Registration) -> io::Result<()> {
    let sections = load("system")?;
    let ntp = sections.iter().find(|s| s.name == "ntp");
    let dhcp = get(ntp, "use_dhcp", "1") == "1";
    let filter = devices(ntp);
    let bind = ntp.is_some_and(|s| enabled(s, "enable_server", false));
    let interface = get(ntp, "interface", "");
    let values = NTP.values(ntp);
    let need_peers = values
        .as_ref()
        .is_some_and(|v| v.get("enabled") != "0" && v.get("use_dhcp") == "1");
    let network = if need_peers || (bind && !interface.is_empty()) {
        request("network.interface", "dump", &BlobBuf::new()).ok()
    } else {
        None
    };
    let rows = network
        .as_ref()
        .and_then(|v| v.get("interface"))
        .and_then(Json::as_array)
        .unwrap_or_default();
    let device = rows
        .iter()
        .find(|row| row.get("interface").and_then(Json::as_str) == Some(interface))
        .and_then(|row| row.get("l3_device"))
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(interface);
    r.reload(&["system"]);
    let mut listen = |which: Option<&str>| {
        r.trigger(
            "interface.*",
            which.map(|s| ("interface", s)),
            vec!["/etc/init.d/sysntpd".into(), "reload".into()],
        )
    };
    if dhcp {
        if filter.is_empty() {
            listen(None);
        }
        for name in &filter {
            listen(Some(name));
        }
    }
    if bind && !device.is_empty() {
        listen(Some(device));
    }
    r.validator(&NTP);
    let Some(v) = values else {
        println!("validation failed");
        return Ok(());
    };
    if v.get("enabled") == "0" {
        return Ok(());
    }
    let mut peers: Vec<_> = v.get("server").split_ascii_whitespace().collect();
    if need_peers {
        merge_peers(&mut peers, &filter, rows);
    }
    if peers.is_empty() && !bind {
        return Ok(());
    }
    if !executable("/sbin/ujail") || !Path::new(CAPS).is_file() || !executable(HOOK) {
        return Err(Error::other("ntpd jail prerequisites absent"));
    }
    let callback = std::fs::symlink_metadata(HOOK)?;
    let own = std::fs::metadata("/proc/self/exe")?;
    if !callback.is_file() || callback.dev() != own.dev() || callback.ino() != own.ino() {
        return Err(Error::other(
            "ntpd callback and service must be staged as a pair",
        ));
    }
    let mut args = vec!["/usr/sbin/ntpd", "-n", "-N"];
    if bind {
        args.push("-l");
        if !device.is_empty() {
            args.extend(["-I", device]);
        }
    }
    args.extend(["-S", HOOK]);
    for peer in peers {
        args.extend(["-p", peer]);
    }
    r.instance("", &args, |b| {
        if bind && !device.is_empty() {
            strings(b, "netdev", &[device]);
        }
        respawn(b, &sections);
        let jail = b.msg_open_table("jail");
        b.msg_string("name", "ntpd").msg_bool("ubus", true);
        let mount = b.msg_open_table("mount");
        b.msg_string(HOOK, "0");
        b.msg_close(mount);
        b.msg_close(jail);
        b.msg_string("capabilities", CAPS)
            .msg_string("user", "ntp")
            .msg_string("group", "ntp")
            .msg_bool("no_new_privs", true);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn supplied_peers_keep_priority_and_dhcp_uses_only_admitted_interfaces() {
        let input = parse(
            r#"[{"interface":"wan","data":{"ntpserver":["10.0.0.1","10.0.0.2"]}},
            {"interface":"lab","data":{"ntpserver":"10.0.0.3"}},
            {"interface":"wan6","data":{"ntpserver":"10.0.0.2 time.example"}}]"#,
        )
        .unwrap();
        let mut peers = vec!["pool.example", "10.0.0.1"];
        merge_peers(&mut peers, &["wan", "wan6"], input.as_array().unwrap());
        assert_eq!(
            peers,
            ["pool.example", "10.0.0.1", "10.0.0.2", "time.example"]
        );
    }
}
