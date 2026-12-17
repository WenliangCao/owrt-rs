//! procd service entry, not PID 1. The kernel supplies the descriptor path
//! as argv[1]; no text from that file is evaluated.

#![forbid(unsafe_code)]

mod alternatives;
#[cfg(test)]
mod alternatives_stage;
mod boot;
mod bridge_default;
mod catalog;
mod config;
pub mod defaults_registry;
mod dhcp_client_id;
mod dhcp_hex;
#[cfg(test)]
mod dhcp_hex_stage;
mod dhcp_lifecycle;
mod dhcp_oro;
mod dhcp_prefix;
mod dhcp_provider;
mod dhcp_release_default;
mod dhcp_setup;
mod dhcp_v4_setup;
mod dhcp_v6_setup;
mod dhcp_vendor;
mod dnsmasq_events;
mod dnsmasq_ipset_default;
mod dnsmasq_resolver_default;
#[cfg(test)]
mod dnsmasq_stage;
mod dnssec_notice;
mod dropbear;
mod firewall;
mod firewall_notice;
mod hotplug;
mod iaid;
#[cfg(test)]
mod iaid_stage;
mod lease_notice;
mod led;
mod links;
mod log;
mod log_defaults;
#[cfg(test)]
mod netifd_provider_stage;
mod netstate;
mod network;
mod network_device;
#[cfg(test)]
mod network_device_stage;
mod network_id_defaults;
mod network_state;
mod ntp;
mod ppp_events;
mod ppp_provider;
mod ppp_setup;
mod ppp_teardown;
mod ppp_unnumbered;
mod proto_notify;
mod rpcd_default;
mod service_command;
mod steering;
mod system;
mod track;
mod uci_defaults;
mod udhcpc_default;
mod uhttpd;
mod uhttpd_default;
mod units;
mod wifi_notice;
mod wire;
mod zonename_default;

use catalog::{Operation, Spec, UNITS, Unit};
use owrt_ubus::json::Json;
use rustix::fs::{Mode, OFlags, open};
use std::fs::{self, File};
use std::io::{self, Error, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::ExitCode;
use wire::{request, service_args};

fn identify(path: &str, root: &Path) -> io::Result<Spec> {
    let source = Path::new(path);
    let canonical = fs::canonicalize(source)?;
    let dir = root.join("etc/init.d");
    let Some(spec) = UNITS.iter().find(|s| canonical == dir.join(s.name)) else {
        return Err(Error::other("unknown service descriptor"));
    };
    if source != canonical
        && !spec
            .links()
            .any(|name| source == root.join("etc/rc.d").join(name))
    {
        return Err(Error::other("unregistered service alias"));
    }
    let meta = fs::symlink_metadata(&canonical)?;
    let record = spec.descriptor();
    if !meta.is_file()
        || meta.uid() != 0
        || meta.mode() & 0o122 != 0o100
        || meta.len() != record.len() as u64
        || fs::read(canonical)? != record.as_bytes()
    {
        return Err(Error::other("untrusted or mismatched service descriptor"));
    }
    Ok(*spec)
}

fn lock(spec: Spec) -> io::Result<File> {
    // S00urngd can precede S10boot's creation of /var/lock.
    // Pin the trusted directory by fd before opening its sticky entry.
    match fs::create_dir("/var/lock") {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let dir = File::from(open(
        "/var/lock",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )?);
    let parent = dir.metadata()?;
    if parent.uid() != 0 || parent.mode() & 0o022 != 0 && parent.mode() & 0o1000 == 0 {
        return Err(Error::other("untrusted procd lock directory"));
    }
    let file = File::from(rustix::fs::openat(
        &dir,
        format!("procd_{}.lock", spec.name),
        OFlags::CREATE | OFlags::WRONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::RUSR | Mode::WUSR,
    )?);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != 0 || meta.nlink() != 1 || meta.mode() & 0o022 != 0 {
        return Err(Error::other("untrusted procd lock"));
    }
    file.lock()?;
    Ok(file)
}

fn states(data: &Json, which: Option<&str>) -> impl Iterator<Item = bool> {
    let list = match data.get("instances") {
        Some(Json::Object(list)) => list.as_slice(),
        _ => &[],
    };
    list.iter()
        .filter(move |(name, _)| which.is_none_or(|s| name == s))
        .filter_map(|(_, item)| match item.get("running") {
            Some(Json::Bool(v)) => Some(*v),
            _ => None,
        })
}

fn describe(entry: Option<&Json>, which: Option<&str>) -> (u8, String) {
    let Some(data) = entry else {
        return (3, "inactive".into());
    };
    if data.get("instances").is_none() && which.is_none() {
        return (0, "active with no instances".into());
    }
    let mut total = 0;
    let active = states(data, which)
        .inspect(|_| total += 1)
        .filter(|v| *v)
        .count();
    match (active, total) {
        (0, 0) => (
            4,
            format!(
                "unknown instance {}",
                which.map_or_else(|| "*".to_string(), |v| format!("\"{v}\""))
            ),
        ),
        (0, _) => (5, "not running".into()),
        _ if active == total => (0, "running".into()),
        _ => (0, format!("running ({active}/{total})")),
    }
}

fn query(spec: Spec, action: &str, which: Option<&str>) -> io::Result<u8> {
    let mut args = service_args(spec.name, None);
    if action == "info" {
        args.msg_bool("verbose", true);
    }
    let result = request("service", "list", &args)?;
    let entry = result.get(spec.name);
    match action {
        "info" => {
            let mut out = io::stdout().lock();
            out.write_all(&result.to_bytes())?;
            writeln!(out)?;
            Ok(0)
        }
        "running" => {
            // The upstream running probe asks for the first matching state,
            // not the aggregate reported by status.
            let up = entry
                .and_then(|data| states(data, which.filter(|s| *s != "*")).next())
                .unwrap_or(false);
            Ok(u8::from(!up))
        }
        _ => {
            let (code, message) = describe(entry, which);
            println!("{message}");
            Ok(code)
        }
    }
}

fn help(script: &str, unit: Unit) {
    println!("Syntax: {script} [command]\n\nAvailable commands:");
    let extra: &[(&str, &str)] = if unit == Unit::Once(Operation::Led) {
        &[
            ("turnon", "Put the LEDs into their default state"),
            ("turnoff", "Turn all LEDs off"),
            ("blink", "Blink all LEDs"),
        ]
    } else if matches!(unit, Unit::Once(_)) {
        &[]
    } else {
        &[
            ("running", "Check if service is running"),
            ("status", "Service status"),
            ("trace", "Start with syscall trace"),
            ("info", "Dump procd service info"),
        ]
    };
    let common = [
        ("start", "Start the service"),
        ("stop", "Stop the service"),
        ("restart", "Restart the service"),
        (
            "reload",
            "Reload configuration files (or restart if service does not implement reload)",
        ),
        ("enable", "Enable service autostart"),
        ("disable", "Disable service autostart"),
        ("enabled", "Check if service is started on boot"),
    ];
    let clients = (unit == Unit::Dropbear).then_some((
        "killclients",
        "Kill dropbear processes except servers and yourself",
    ));
    for (name, description) in common.iter().chain(&clients).chain(extra) {
        println!("\t{name:<16}{description}");
    }
    println!();
}

fn run() -> io::Result<u8> {
    let mut argv = std::env::args_os();
    let program = argv.next().unwrap_or_default();
    if let Some(event) = Path::new(&program)
        .file_name()
        .and_then(ppp_events::Event::from_applet)
    {
        return ppp_events::run(event, argv);
    }
    if Path::new(&program)
        .file_name()
        .is_some_and(|name| name == "dhcp-script.sh")
    {
        return dnsmasq_events::run(argv);
    }
    if Path::new(&program)
        .file_name()
        .is_some_and(|s| s == "service")
    {
        return service_command::run(argv);
    }
    if Path::new(&program)
        .file_name()
        .is_some_and(|s| s == "odhcpd-update")
    {
        lease_notice::run();
        return Ok(0);
    }
    if Path::new(&program)
        .file_name()
        .is_some_and(|s| s == "owrt-hotplug-dispatch-v1")
    {
        let path = argv
            .next()
            .ok_or_else(|| Error::other("missing hotplug path"))?;
        return hotplug::run_one(&path);
    }
    if Path::new(&program)
        .file_name()
        .is_some_and(|s| s == "hotplug-call")
    {
        return hotplug::run(argv);
    }
    if Path::new(&program)
        .file_name()
        .is_some_and(|name| name == "default.script")
    {
        return udhcpc_default::run(argv);
    }
    if Path::new(&program)
        .file_name()
        .is_some_and(|s| s == "led.sh")
    {
        return led::command::run(argv);
    }
    if let Some(provider) = Path::new(&program)
        .file_name()
        .and_then(dhcp_provider::Provider::from_applet)
    {
        return dhcp_provider::run(provider, argv);
    }
    if Path::new(&program)
        .file_name()
        .is_some_and(|s| s == "ppp.sh")
    {
        return ppp_provider::run(argv);
    }
    if Path::new(&program)
        .file_name()
        .is_some_and(|s| s == "ntpd-hotplug")
    {
        let action = argv
            .next()
            .and_then(|s| s.into_string().ok())
            .unwrap_or_default();
        ntp::hotplug(&action)?;
        return Ok(0);
    }
    if Path::new(&program)
        .file_name()
        .is_some_and(|s| s == "packet-steering.uc")
    {
        return steering::applet(argv.map(|v| v.to_string_lossy().into_owned())).map(|()| 0);
    }
    let script = argv
        .next()
        .and_then(|s| s.into_string().ok())
        .ok_or_else(|| Error::other("missing descriptor"))?;
    if script == catalog::HOTPLUG_SWITCH {
        let path = argv.next().unwrap_or_default();
        return hotplug::handler(&path);
    }
    if script == dhcp_release_default::ACTION {
        return dhcp_release_default::run();
    }
    if script == zonename_default::ACTION {
        return zonename_default::run();
    }
    if script == uhttpd_default::ACTION {
        return uhttpd_default::run();
    }
    if script == dnsmasq_ipset_default::ACTION {
        return dnsmasq_ipset_default::run();
    }
    if script == dnsmasq_resolver_default::ACTION {
        return dnsmasq_resolver_default::run();
    }
    if script == alternatives::ACTION {
        return alternatives::run(argv);
    }
    if script == network_state::ACTION {
        return network_state::run(argv);
    }
    if script == network_device::ACTION {
        use std::os::unix::ffi::OsStrExt as _;
        let field = argv
            .next()
            .and_then(|token| network_device::Field::parse(token.as_bytes()))
            .ok_or_else(|| Error::other("unknown network snapshot field"))?;
        let interface = argv
            .next()
            .ok_or_else(|| Error::other("missing interface selector"))?;
        if argv.next().is_some() {
            return Err(Error::other("unexpected device query argument"));
        }
        let cache = std::env::var_os("__NETWORK_CACHE").unwrap_or_else(|| "{}".into());
        return network_device::run(
            cache.as_bytes(),
            interface.as_bytes(),
            field,
            std::io::stdout().lock(),
        );
    }
    if script == dhcp_hex::ACTION {
        use std::os::unix::ffi::OsStrExt as _;
        let input = argv
            .next()
            .ok_or_else(|| Error::other("missing hexadecimal text"))?;
        if argv.next().is_some() {
            return Err(Error::other("unexpected hexadecimal text argument"));
        }
        return dhcp_hex::run(input.as_bytes(), std::io::stdout().lock());
    }
    if script == iaid::ACTION {
        let name = argv
            .next()
            .ok_or_else(|| Error::other("missing IAID interface"))?;
        if argv.next().is_some() {
            return Err(Error::other("unexpected IAID argument"));
        }
        use std::os::unix::ffi::OsStrExt as _;
        return iaid::run(name.as_bytes(), std::io::stdout().lock());
    }
    if let Some(hook) = defaults_registry::Hook::from_action(&script) {
        use defaults_registry::Hook;
        return match hook {
            Hook::Bridges => bridge_default::run(),
            Hook::Ula => network_id_defaults::run(network_id_defaults::Kind::Ula),
            Hook::Duid => network_id_defaults::run(network_id_defaults::Kind::Duid),
            Hook::LogSettings => log_defaults::run(),
            Hook::RpcdSocket => rpcd_default::run(),
        };
    }
    let action = argv
        .next()
        .and_then(|s| s.into_string().ok())
        .unwrap_or_default();
    if script == "notify" && argv.len() == 0 {
        track::notify(&action)?;
        return Ok(0);
    }
    let action = action.as_str();
    let instance = argv
        .next()
        .and_then(|s| s.into_string().ok())
        .filter(|s| !s.is_empty());
    let which = instance.as_deref();
    let offline = std::env::var_os("IPKG_INSTROOT").filter(|s| !s.is_empty());
    let root = offline.as_deref().map_or_else(|| Path::new("/"), Path::new);
    let spec = identify(&script, root)?;
    // These rc.common scripts acquire the same lock when sourced,
    // before status probes as well as mutations. An offline image must
    // never take locks in the running system.
    let early = (offline.is_none()
        && matches!(spec.unit, Unit::Network | Unit::Firewall | Unit::Dropbear))
    .then(|| lock(spec))
    .transpose()?;
    if matches!(action, "enable" | "disable" | "enabled") {
        return Ok(u8::from(!links::change(
            &root.join("etc/rc.d"),
            spec,
            action,
        )?));
    }
    if offline.is_some() {
        return Err(Error::other("offline roots only support link operations"));
    }
    if let Unit::Once(task) = spec.unit {
        let _guard = (task == Operation::Led).then(|| lock(spec)).transpose()?;
        return boot::run(task, &script, action, which);
    }
    match action {
        "info" | "status" | "running" => return query(spec, action, which),
        "depends" => return Ok(0),
        "killclients" if spec.unit == Unit::Dropbear => return dropbear::kill_clients(&script),
        "boot" | "start" | "stop" | "shutdown" | "restart" | "reload" | "trace" => {}
        _ => {
            help(&script, spec.unit);
            return Ok(0);
        }
    }
    let _guard = match early {
        Some(file) => file,
        None => lock(spec)?,
    };
    // Firewall restart is not stop plus start.
    match (spec.unit, action) {
        (Unit::Dropbear, "shutdown") => return dropbear::shutdown(),
        (Unit::Firewall, "restart") => return Ok(firewall::Action::Restart.run()),
        (Unit::Firewall, "reload") => return Ok(firewall::Action::Reload.run()),
        (Unit::Network, "reload") => return network::reload(),
        (Unit::Network, "shutdown") => {
            network::drain(network::Drain::Shutdown);
            return Ok(0);
        }
        _ => {}
    }
    if matches!(action, "stop" | "shutdown" | "restart") {
        match spec.unit {
            Unit::Network => network::drain(network::Drain::Stop),
            Unit::Firewall => {
                // The script removes the trigger subscription even if
                // flush reported an error; fw4 owns its diagnostics.
                firewall::Action::Flush.run();
            }
            _ => {}
        }
        let args = service_args(spec.name, which.filter(|_| action != "shutdown"));
        let deleted = request("service", "delete", &args);
        match deleted {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => eprintln!("Command failed: Not found"),
            Err(e) => return Err(e),
        }
        if action != "restart" {
            return Ok(0);
        }
    }
    if action == "reload" && spec.unit == Unit::Steering {
        steering::reload()?;
        return Ok(0);
    }
    if action == "reload" && spec.unit == Unit::System {
        system::apply()?;
        return Ok(0);
    }
    if action == "reload" && matches!(spec.unit, Unit::Rpcd | Unit::Odhcpd | Unit::Urngd) {
        let target = if spec.unit == Unit::Urngd {
            "/sbin/urngd"
        } else {
            spec.name
        };
        request("service", "signal", &service_args(target, None))?;
    } else {
        let quiet = spec.unit == Unit::Firewall && action == "boot";
        let method = if which.is_some() && action != "reload" && !quiet {
            "add"
        } else {
            "set"
        };
        let trace =
            action == "trace" || std::env::var_os("TRACE_SYSCALLS").is_some_and(|s| !s.is_empty());
        let registration = units::define(spec, &script, trace, action == "boot")?;
        if spec.unit == Unit::Firewall {
            // An early hotplug may already have started the firewall.
            // Register both repair triggers even on a nonzero fw4 exit.
            let cmd = if quiet {
                firewall::Action::Boot
            } else {
                firewall::Action::Start
            };
            cmd.run();
        }
        // A transient sysfs failure must not discard the triggers that can
        // repair it on the next interface event.
        let result = if spec.unit == Unit::Steering {
            steering::reload()
        } else {
            Ok(())
        };
        request("service", method, &registration)?;
        result?;
    }
    Ok(0)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("owrt-init: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn status_is_not_the_first_running_probe() {
        let data = parse(r#"{"instances":{"a":{"running":false},"b":{"running":true}}}"#).unwrap();
        assert_eq!(states(&data, None).next(), Some(false));
        assert_eq!(describe(Some(&data), None), (0, "running (1/2)".into()));
        assert_eq!(describe(Some(&data), Some("a")), (5, "not running".into()));
        assert_eq!(
            describe(Some(&data), Some("missing")),
            (4, "unknown instance \"missing\"".into())
        );
        assert_eq!(describe(None, None), (3, "inactive".into()));
        assert_eq!(
            describe(Some(&Json::Object(vec![])), None),
            (0, "active with no instances".into())
        );
    }
}
