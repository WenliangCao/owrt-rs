//! Native init bodies. Common fields use the same procd request builder.
//! No daemon process is moved inside the service manager.

use crate::catalog::{Spec, Unit};
use crate::config::{enabled, get, load, respawn};
use crate::wire::{Registration, Schema, strings};
use owrt_ubus::BlobBuf;
use owrt_uci::{Section, validate::Rule};
use rustix::{
    fs::{Mode, OFlags, fchown, open},
    process::{Gid, Uid},
};
use std::fs;
use std::io::{self, Error, ErrorKind};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;

pub fn define(spec: Spec, script: &str, trace: bool, boot: bool) -> io::Result<BlobBuf> {
    let mut reg = Registration::new(spec, script, trace);
    match spec.unit {
        Unit::Once(_) => return Err(Error::other("not a supervised service")),
        Unit::Urngd => reg.instance("", &["/sbin/urngd"], |_| {})?,
        Unit::Seed => reg.instance("urandom_seed", &["/sbin/urandom_seed"], redirect)?,
        Unit::Rpcd => rpcd(&mut reg, &load("rpcd")?, &load("system")?)?,
        Unit::Odhcpd => {
            let system = load("system")?;
            reg.instance("", &["/usr/sbin/odhcpd"], |b| respawn(b, &system))?;
            reg.reload(&["dhcp", "network", "system"]);
        }
        Unit::Radius => radius(
            &mut reg,
            &load("radius")?,
            fs::read_to_string("/proc/sys/kernel/hostname")?.trim_end(),
        )?,
        Unit::UbiHealth => ubi(&mut reg, &load("ubihealthd")?)?,
        Unit::Cron => cron(&mut reg, &load("system")?)?,
        Unit::Wpad => wpad(&mut reg)?,
        Unit::Httpd => crate::uhttpd::register(&mut reg)?,
        Unit::Dropbear => crate::dropbear::register(&mut reg, boot)?,
        Unit::Network => crate::network::register(
            &mut reg,
            &load("system")?,
            Path::new("/proc/sys/net/ipv6").exists(),
            Path::new("/proc/sys/kernel/core_pattern").exists(),
        )?,
        Unit::Firewall => {
            reg.reload(&["firewall"]);
            reg.trigger(
                "service.data.update",
                Some(("name", "firewall")),
                vec![spec.path(), "reload".into()],
            );
        }
        Unit::System => crate::system::system(&mut reg)?,
        Unit::Log => crate::log::register(&mut reg, boot)?,
        Unit::Gpio => crate::system::gpio(&mut reg)?,
        Unit::Track => crate::track::register(&mut reg)?,
        Unit::Steering => {
            reg.reload(&["network", "firewall"]);
            reg.trigger("interface.*", None, vec![spec.path(), "reload".into()]);
        }
        Unit::Ntp => crate::ntp::register(&mut reg)?,
    }
    reg.finish()
}

fn redirect(b: &mut BlobBuf) {
    b.msg_bool("stdout", true).msg_bool("stderr", true);
}

fn rpcd(r: &mut Registration, sections: &[Section], system: &[Section]) -> io::Result<()> {
    let conf = sections.iter().find(|s| s.ty == "rpcd");
    let mut args = vec!["/sbin/rpcd"];
    for (flag, key) in [("-s", "socket"), ("-t", "timeout")] {
        let v = get(conf, key, "");
        if !v.is_empty() {
            args.extend([flag, v]);
        }
    }
    r.instance("", &args, |b| respawn(b, system))
}

fn radius(r: &mut Registration, sections: &[Section], host: &str) -> io::Result<()> {
    for s in sections
        .iter()
        .filter(|s| s.ty == "radius" && !enabled(s, "disabled", false))
    {
        let mut args = vec!["/usr/sbin/hostapd-radius"];
        for (flag, key, default) in [
            ("-l", "log_level", "3"),
            ("-C", "ca_cert", ""),
            ("-c", "cert", ""),
            ("-k", "key", ""),
            ("-s", "clients", ""),
            ("-u", "users", ""),
            ("-p", "auth_port", "1812"),
            ("-P", "acct_port", "1813"),
            ("-i", "identity", host),
        ] {
            args.extend([flag, get(Some(s), key, default)]);
        }
        if enabled(s, "ipv6", true) {
            args.push("-6");
        }
        r.instance(&s.name, &args, redirect)?;
    }
    r.reload(&["radius"]);
    Ok(())
}

fn ubi(r: &mut Registration, sections: &[Section]) -> io::Result<()> {
    for s in sections
        .iter()
        .filter(|s| s.ty == "ubi-device" && enabled(s, "enable", true))
    {
        let mut args = vec![
            "/usr/sbin/ubihealthd",
            "-f",
            "-d",
            get(Some(s), "device", ""),
        ];
        let interval = get(Some(s), "interval", "");
        if !interval.is_empty() {
            args.extend(["-i", interval]);
        }
        r.instance("", &args, |_| {})?;
    }
    Ok(())
}

const CRON: Schema = Schema {
    package: "system",
    section: "system",
    fields: &["cronloglevel:uinteger"],
};

fn cron(r: &mut Registration, system: &[Section]) -> io::Result<()> {
    r.validator(&CRON);
    let entries = match fs::read_dir("/etc/crontabs") {
        Ok(v) => v,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    // The existing command repeatedly *sets*, rather than appends,
    // procd's file argument. Preserve its last non-dot glob entry.
    let mut last = None;
    for entry in entries {
        let p = entry?;
        if !p.file_name().as_encoded_bytes().starts_with(b".") {
            last = last.max(Some(p.path()));
        }
    }
    let Some(watched) = last else { return Ok(()) };
    let level = get(
        system.iter().find(|s| s.ty == "system"),
        "cronloglevel",
        "7",
    );
    if !Rule::compile(b"uinteger").is_ok_and(|rule| rule.validate(level.as_bytes()).is_some()) {
        println!("validation failed");
        return Ok(());
    }
    fs::create_dir_all("/var/spool/cron")?;
    let link = Path::new("/var/spool/cron/crontabs");
    match symlink("/etc/crontabs", link) {
        Ok(()) => {}
        Err(e)
            if e.kind() == ErrorKind::AlreadyExists
                && fs::read_link(link)? == Path::new("/etc/crontabs") => {}
        Err(e) => return Err(e),
    }
    r.instance(
        "",
        &["/usr/sbin/crond", "-f", "-c", "/etc/crontabs", "-l", level],
        |b| {
            let files = b.msg_open_array("file");
            b.msg_string_bytes("", watched.as_os_str().as_encoded_bytes());
            b.msg_close(files);
            respawn(b, system);
        },
    )
}

pub fn executable(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
}

fn network_id(path: &str) -> io::Result<u32> {
    fs::read_to_string(path)?
        .lines()
        .find(|s| s.starts_with("network:"))
        .and_then(|s| s.split(':').nth(2))
        .and_then(|s| s.parse().ok())
        .filter(|&n| n > 0 && n < u32::MAX)
        .ok_or_else(|| Error::other("invalid network account"))
}

fn wpad(r: &mut Registration) -> io::Result<()> {
    const CAPS: &str = "/etc/capabilities/wpad.json";
    for (exe, name, instance) in [
        ("/usr/sbin/hostapd", "hostapd", "hostapd"),
        ("/usr/sbin/wpa_supplicant", "wpa_supplicant", "supplicant"),
    ] {
        if !executable(exe) {
            continue;
        }
        // This profile requires jail. Never silently turn a failed account,
        // capability or mount check into an unconfined root daemon.
        if !executable("/sbin/ujail") || !Path::new(CAPS).is_file() {
            return Err(Error::other("wpad jail prerequisites absent"));
        }
        let uid = Uid::from_raw(network_id("/etc/passwd")?);
        let gid = Gid::from_raw(network_id("/etc/group")?);
        let path = format!("/var/run/{name}");
        fs::create_dir_all(&path)?;
        let fd = open(
            &path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        fchown(fd, Some(uid), Some(gid))?;
        let socket = format!("{path}/global");
        let mut command = vec![exe];
        if instance == "supplicant" {
            command.push("-n");
        }
        command.extend(["-s", "-g", &socket]);
        r.instance(instance, &command, |b| {
            strings(b, "respawn", &["3600", "1", "0"]);
            let limits = b.msg_open_table("limits");
            b.msg_string("core", "unlimited");
            b.msg_close(limits);
            let jail = b.msg_open_table("jail");
            b.msg_string("name", name);
            let mount = b.msg_open_table("mount");
            b.msg_close(mount);
            b.msg_close(jail);
            b.msg_string("capabilities", CAPS)
                .msg_string("user", "network")
                .msg_string("group", "network")
                .msg_bool("no_new_privs", true);
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::UNITS;
    use owrt_ubus::{convert::fields_to_json, json::Json};
    use owrt_uci::{Opt, OptionValue};

    fn section(name: &str, ty: &str, fields: &[(&str, &str)]) -> Section {
        Section {
            ty: ty.into(),
            name: name.into(),
            anonymous: false,
            options: fields
                .iter()
                .map(|(k, v)| Opt {
                    name: (*k).into(),
                    value: OptionValue::Str(v.as_bytes().into()),
                })
                .collect(),
        }
    }
    fn builder(name: &str) -> Registration {
        let spec = *UNITS.iter().find(|u| u.name == name).unwrap();
        Registration::new(spec, &spec.path(), false)
    }
    #[test]
    fn rpcd_socket_is_one_argument_and_timeout_is_optional() -> io::Result<()> {
        let mut r = builder("rpcd");
        rpcd(
            &mut r,
            &[section("manager", "rpcd", &[("socket", "/test/a b")])],
            &[section("prefs", "service", &[("respawn_timeout", "7")])],
        )?;
        let data = fields_to_json(r.finish()?.payload()).unwrap();
        let entry = data.get("instances").unwrap().get("instance1").unwrap();
        assert_eq!(
            entry.get("command").unwrap().to_compact(),
            r#"["/sbin/rpcd","-s","/test/a b"]"#
        );
        assert_eq!(
            entry.get("respawn").unwrap().to_compact(),
            r#"["3600","7","5"]"#
        );
        Ok(())
    }
    #[test]
    fn disabled_units_never_consume_generated_instance_ids() -> io::Result<()> {
        let mut r = builder("ubihealthd");
        ubi(
            &mut r,
            &[
                section("bad", "ubi-device", &[("enable", "off")]),
                section("a", "ubi-device", &[("device", "/dev/ubi7")]),
            ],
        )?;
        let data = fields_to_json(r.finish()?.payload()).unwrap();
        assert_eq!(
            data.get("instances").unwrap().to_compact(),
            r#"{"instance1":{"command":["/usr/sbin/ubihealthd","-f","-d","/dev/ubi7"]}}"#
        );
        Ok(())
    }
    #[test]
    fn radius_preserves_empty_arguments_and_section_name() -> io::Result<()> {
        let mut r = builder("radius");
        radius(
            &mut r,
            &[section("guest", "radius", &[("ipv6", "no")])],
            "Atlas",
        )?;
        let data = fields_to_json(r.finish()?.payload()).unwrap();
        let instance = data.get("instances").unwrap().get("guest").unwrap();
        let command = instance.get("command").and_then(Json::as_array).unwrap();
        assert_eq!(command[4].as_str(), Some(""));
        assert_eq!(command.last().and_then(Json::as_str), Some("Atlas"));
        Ok(())
    }
    #[test]
    fn httpd_command_fields_and_reload_delays_stay_ordered() -> io::Result<()> {
        let mut reg = builder("uhttpd");
        let mut http = section(
            "main",
            "uhttpd",
            &[
                ("config", "/etc/custom.conf"),
                ("home", "/www"),
                ("listen_http", "0.0.0.0:80 [::]:80"),
                ("rfc1918_filter", "yes"),
                ("no_symlinks", "no"),
            ],
        );
        http.options.push(Opt {
            name: "index_page".into(),
            value: OptionValue::List(vec!["a.htm".into(), "b.htm".into()]),
        });
        crate::uhttpd::define(
            &mut reg,
            &[section("off", "uhttpd", &[("enabled", "0")]), http],
            &[section("sys", "system", &[("hostname", "Example router")])],
        )?;
        let expected = owrt_ubus::json::parse(
            r#"{
                "name":"uhttpd","script":"/etc/init.d/uhttpd",
                "instances":{"instance1":{
                    "respawn":["3600","5","5"],"stderr":true,
                    "command":["/usr/sbin/uhttpd","-f","-h","/www","-r","Example router",
                        "-c","/etc/custom.conf","-n","3","-R","-p","0.0.0.0:80",
                        "-p","[::]:80","-I","a.htm","-I","b.htm"]
                }},
                "triggers":[
                    ["config.change",["if",["eq","package","uhttpd"],["run_script","/etc/init.d/uhttpd","reload"]],1000],
                    ["acme.renew",[["run_script","/etc/init.d/uhttpd","reload"]],5000]
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(
            reg.finish()?.payload(),
            owrt_ubus::convert::object_to_payload(&expected)
        );
        Ok(())
    }
}
