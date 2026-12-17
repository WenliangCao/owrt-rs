//! S19 Dropbear registration. No Shell expansion of UCI values; procd
//! owns the server, Dropbear owns authentication and key formats.
mod bind;
mod keys;
mod legacy;
mod processes;
#[cfg(test)]
mod tests;

use crate::{
    config::{self, Values},
    wire::{Registration, Schema, request, strings},
};
use bind::Binding;
use owrt_ubus::{BlobBuf, json::Json};
use owrt_uci::{OptionValue, Section};
use std::{collections::BTreeSet, io, num::NonZeroU16};

pub use processes::{kill_clients, shutdown};

const NAME: &str = "dropbear";
const PROGRAM: &str = "/usr/sbin/dropbear";
const SCHEMA: Schema = Schema {
    package: NAME,
    section: NAME,
    fields: &[
        "PasswordAuth:bool:1",
        "enable:bool:1",
        "DirectInterface:string",
        "Interface:string",
        "GatewayPorts:bool:0",
        "ForceCommand:string",
        "RootPasswordAuth:bool:1",
        "RootLogin:bool:1",
        "rsakeyfile:file",
        "keyfile:list(file)",
        "BannerFile:file",
        "Port:port:22",
        "SSHKeepAlive:uinteger:300",
        "IdleTimeout:uinteger:0",
        "MaxAuthTries:uinteger:3",
        "RecvWindowSize:uinteger:0",
        "LocalPortForward:bool:1",
        "RemotePortForward:bool:1",
        "mdns:bool:1",
    ],
};

// The label is not redundant: the two public roots preserve "0022"
// in the procd command and the service name but publish numeric port 22.
#[derive(Clone, Copy)]
struct Port<'a> {
    label: &'a str,
    value: NonZeroU16,
}

fn advertise(msg: &mut BlobBuf, port: Port<'_>) {
    let data = msg.msg_open_table("data");
    let registry = msg.msg_open_table("mdns");
    let service = msg.msg_open_table(&format!("ssh_{}", port.label));
    msg.msg_string("service", "_ssh._tcp.local")
        .msg_u32("port", u32::from(port.value.get()));
    strings(msg, "txt", &["daemon=dropbear"]);
    msg.msg_close(service);
    msg.msg_close(registry);
    msg.msg_close(data);
}

fn values<'a>(section: &'a Section, key: &'static str) -> impl Iterator<Item = &'a str> {
    section
        .options
        .iter()
        .filter(move |opt| opt.name == key)
        .flat_map(|opt| match &opt.value {
            OptionValue::List(files) => files.as_slice(),
            OptionValue::Str(file) => std::slice::from_ref(file),
        })
        .filter_map(|file| std::str::from_utf8(file).ok())
        .filter(|s| !s.is_empty())
}

struct Prepared<'a> {
    command: Vec<String>,
    port: Port<'a>,
    legacy: bool,
}

fn instance<'a>(
    section: &Section,
    settings: &'a Values,
    binding: Binding<'_>,
    defaults: bool,
    mut verified: impl FnMut(&str) -> bool,
) -> Option<Prepared<'a>> {
    let get = |key: &str| settings.get(key);
    let label = settings.get("Port");
    let port = Port {
        label,
        value: label.parse().ok()?,
    };
    if section.name.is_empty()
        || !section
            .name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return None;
    }
    let mut args = vec![
        PROGRAM.into(),
        "-F".into(),
        "-P".into(),
        format!("/var/run/dropbear.{}.pid", section.name),
    ];
    binding.append(&mut args, port);
    // An unconverted boolean must never turn an explicit restriction
    // into Dropbear's more permissive default.
    let flag = |args: &mut Vec<String>, key: &str, bit: &str, opt: &str| {
        let value = get(key);
        if !matches!(value, "0" | "1") {
            return None;
        }
        if value == bit {
            args.push(opt.into())
        }
        Some(())
    };
    flag(&mut args, "PasswordAuth", "0", "-s")?;
    flag(&mut args, "GatewayPorts", "1", "-a")?;
    flag(&mut args, "LocalPortForward", "0", "-j")?;
    flag(&mut args, "RemotePortForward", "0", "-k")?;
    if !get("ForceCommand").is_empty() {
        args.extend(["-c".into(), get("ForceCommand").into()]);
    }
    flag(&mut args, "RootPasswordAuth", "0", "-g")?;
    flag(&mut args, "RootLogin", "0", "-w")?;
    let mut explicit = false;
    let mut accepted = false;
    let mut legacy = false;
    for (file, old) in values(section, "keyfile")
        .map(|s| (s, false))
        .chain([(get("rsakeyfile"), true)])
        .filter(|(file, _)| !file.is_empty())
    {
        explicit = true;
        if verified(file) {
            args.extend(["-r".into(), file.into()]);
            accepted = true;
            legacy |= old;
        } else {
            eprintln!("dropbear: rejected an unverified custom host identity");
        }
    }
    if !accepted && (explicit || !defaults) {
        return None;
    }
    if !get("BannerFile").is_empty() {
        args.extend(["-b".into(), get("BannerFile").into()]);
    }
    for (key, option) in [
        ("IdleTimeout", "-I"),
        ("SSHKeepAlive", "-K"),
        ("MaxAuthTries", "-T"),
        ("RecvWindowSize", "-W"),
    ] {
        let label = get(key);
        let value = label.parse::<u32>().ok()?;
        if value == 0 {
            continue;
        }
        // Dropbear MAX_RECV_WINDOW in the pinned builds.
        const MAX_WINDOW: u32 = 10 * 1024 * 1024;
        let text = if key == "RecvWindowSize" && value > MAX_WINDOW {
            MAX_WINDOW.to_string()
        } else {
            label.to_owned()
        };
        args.extend([option.into(), text]);
    }
    Some(Prepared {
        command: args,
        port,
        legacy,
    })
}

// Read at most one netifd snapshot per service operation. Unlike a
// default binding, a missing explicitly configured network must remain
// unavailable until an interface trigger tells us to retry.
fn project(
    reg: &mut Registration,
    sections: &[Section],
    system: &[Section],
    boot: bool,
    defaults: bool,
    snapshot: impl FnOnce() -> Json,
    mut verified: impl FnMut(&str) -> bool,
) -> io::Result<bool> {
    let active = || {
        sections
            .iter()
            .filter(|s| s.ty == NAME && config::enabled(s, "enable", true))
    };
    let interfaces: BTreeSet<_> = active().flat_map(bind::names).collect();
    let observed = std::cell::LazyCell::new(snapshot);
    let mut old_format = 0_usize;
    for section in active() {
        let Some(settings) = SCHEMA.values(Some(section)) else {
            println!("validation failed");
            continue;
        };
        if settings.get("enable") != "1" {
            continue;
        }
        let direct = settings.get("DirectInterface");
        let legacy = settings.get("Interface");
        let lookup = !direct.trim().is_empty() || (!boot && !legacy.trim().is_empty());
        let table = if lookup { &*observed } else { &Json::Null };
        let Some(binding) = Binding::resolve(table, direct, legacy, boot) else {
            if !boot {
                eprintln!("dropbear: requested binding unavailable; waiting for an interface event")
            }
            continue;
        };
        let Some(Prepared {
            command,
            port,
            legacy,
        }) = instance(section, &settings, binding, defaults, &mut verified)
        else {
            eprintln!("dropbear: refusing an incomplete or invalid instance");
            continue;
        };
        old_format += usize::from(legacy);
        let args: Vec<_> = command.iter().map(String::as_str).collect();
        reg.instance("", &args, |msg| {
            if settings.get("mdns") == "1" {
                advertise(msg, port)
            }
            config::respawn(msg, system);
        })?;
    }
    reg.reload(&[NAME]);
    for name in interfaces {
        reg.trigger(
            "interface.*",
            Some(("interface", name)),
            vec!["/etc/init.d/dropbear".into(), "reload".into()],
        );
    }
    reg.validator(&SCHEMA);
    Ok(old_format != 0
        && old_format
            == sections
                .iter()
                .filter(|s| s.find_option("rsakeyfile").is_some())
                .count())
}

pub fn register(reg: &mut Registration, boot: bool) -> io::Result<()> {
    let sections = config::load(NAME)?;
    let system = config::load("system")?;
    let defaults = keys::prepare()?;
    let migrate = project(
        reg,
        &sections,
        &system,
        boot,
        defaults,
        || request("network.interface", "dump", &BlobBuf::new()).unwrap_or(Json::Null),
        keys::custom,
    )?;
    if migrate {
        match legacy::upgrade(&sections) {
            Ok(true) => eprintln!(
                "dropbear: migrated rsakeyfile; original saved as dropbear.before-upgrade"
            ),
            Ok(false) => eprintln!(
                "dropbear: retaining legacy rsakeyfile; migrate via a separate reviewed configuration change"
            ),
            Err(_) => eprintln!(
                "dropbear: migration not confirmed; inspect configuration and backup before retrying"
            ),
        }
    }
    Ok(())
}
