//! Emit an overlay ONLY into a new directory. Never change rc.d selection.

#![forbid(unsafe_code)]

#[path = "../src/catalog.rs"]
mod catalog;
#[path = "../src/defaults_registry.rs"]
pub mod defaults_registry;
#[path = "../src/dnsmasq_stage.rs"]
mod dnsmasq_stage;

use catalog::{HOTPLUG, HOTPLUG_HANDLERS, PROGRAM, UNITS, hotplug_descriptor};
use defaults_registry::Hook;
use std::fs;
use std::io::{self, Error, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

// Trusted, public, extracted roots only. Pin the actual bodies, not just
// START and STOP: different scripts can share all their metadata.
fn verify(rom: &Path, defaults: &[Hook]) -> io::Result<Vec<catalog::Spec>> {
    let source = include_str!("originals.sha256");
    // Match both changed originals as a set. Never admit a new script
    // body merely by filename, or use a 25.12.6 pin on a 25.12.7 root.
    let release = fs::read_to_string(rom.join("etc/openwrt_release"))?;
    let overrides = if release
        .lines()
        .any(|line| line == "DISTRIB_RELEASE='25.12.7'")
    {
        include_str!("originals-25.12.7.sha256")
    } else {
        ""
    };
    let mut files = String::new();
    let mut check = |path: &str| -> io::Result<()> {
        let path = path.trim_start_matches('/');
        let line = overrides
            .lines()
            .chain(source.lines())
            .find(|line| line.get(66..) == Some(path))
            .ok_or_else(|| Error::other("missing source pin"))?;
        if !fs::symlink_metadata(rom.join(path))?.is_file() {
            return Err(Error::other("expected an ordinary source file"));
        }
        files.push_str(line);
        files.push('\n');
        Ok(())
    };
    if !fs::symlink_metadata(rom.join("usr/libexec/platform/packet-steering.sh"))
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        return Err(Error::other("platform-specific steering is not supported"));
    }
    check("usr/libexec/network/packet-steering.uc")?;
    check("usr/sbin/ntpd-hotplug")?;
    check("sbin/service")?;
    check("usr/sbin/odhcpd-update")?;
    check(HOTPLUG)?;
    for path in HOTPLUG_HANDLERS {
        check(path)?;
    }
    check("usr/lib/dnsmasq/dhcp-script.sh")?;
    for name in ["ppp-up", "ppp6-up", "ppp-down"] {
        check(&format!("lib/netifd/{name}"))?;
    }
    check("usr/share/udhcpc/default.script")?;
    for hook in defaults {
        check(hook.spec().path)?;
    }
    check("etc/uci-defaults/00_uhttpd_ubus")?;
    check("etc/uci-defaults/15_migrate-time-zonename")?;
    check("etc/uci-defaults/14_migrate-dhcp-release")?;
    check("etc/uci-defaults/50-dnsmasq-migrate-resolv-conf-auto.sh")?;
    check("etc/uci-defaults/50-dnsmasq-migrate-ipset.sh")?;
    check("lib/functions/network.sh")?;
    check("lib/functions.sh")?;
    check("lib/netifd/proto/ppp.sh")?;
    check("lib/netifd/proto/dhcp.sh")?;
    check("lib/netifd/proto/dhcpv6.sh")?;
    // init_switch and wifi down source all *.sh files in these directories.
    // None of the supported scripts provides a target-specific setup hook.
    for dir in ["lib/network", "lib/wifi"] {
        let path = rom.join(dir);
        if !fs::symlink_metadata(&path)?.is_dir() {
            return Err(Error::other("invalid hook directory"));
        }
        for entry in fs::read_dir(path)? {
            let name = entry?.file_name();
            if name.as_encoded_bytes().ends_with(b".sh")
                && !(dir == "lib/network" && name == "config.sh")
            {
                return Err(Error::other("unverified network setup hook"));
            }
        }
    }
    check("lib/network/config.sh")?;
    check("sbin/wifi")?;
    check("sbin/led.sh")?;
    check("sbin/ifup")?;
    if fs::read_link(rom.join("sbin/ifdown"))? != Path::new("ifup") {
        return Err(Error::other("unexpected ifdown handler"));
    }
    check("etc/diag.sh")?;
    check("lib/functions/leds.sh")?;
    match fs::read_dir(rom.join("usr/libexec/led-trigger")) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(Error::other("external LED trigger requires a provider"));
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut units = vec![];
    for &spec in UNITS {
        let source = rom.join(spec.path().trim_start_matches('/'));
        if spec.unit == catalog::Unit::Radius
            && fs::symlink_metadata(&source).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        {
            continue;
        }
        check(&spec.path())?;
        let original = fs::read_to_string(source)?;
        if !original.starts_with("#!/bin/sh /etc/rc.common\n")
            || !spec
                .descriptor()
                .lines()
                .skip(1)
                .all(|key| original.lines().any(|s| s == key))
        {
            return Err(Error::other("unexpected init metadata"));
        }
        units.push(spec);
    }
    let mut child = Command::new("sha256sum")
        .args(["--strict", "--check", "--status", "-"])
        .current_dir(rom)
        .stdin(Stdio::piped())
        .spawn()?;
    let sent = child
        .stdin
        .take()
        .ok_or_else(|| Error::other("missing checksum pipe"))?
        .write_all(files.as_bytes());
    let status = child.wait()?;
    sent?;
    if !status.success() {
        return Err(Error::other("unsupported original service or NTP callback"));
    }
    Ok(units)
}

const DNSMASQ_INIT: &str = "etc/init.d/dnsmasq";
fn dnsmasq_init(rom: &Path) -> io::Result<String> {
    let path = rom.join(DNSMASQ_INIT);
    if !fs::symlink_metadata(&path)?.is_file() {
        return Err(Error::other("expected an ordinary dnsmasq init file"));
    }
    let original = fs::read_to_string(path)?;
    let mut child = Command::new("sha256sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let sent = child
        .stdin
        .take()
        .ok_or_else(|| Error::other("missing checksum pipe"))?
        .write_all(original.as_bytes());
    let checksum = child.wait_with_output()?;
    sent?;
    let pins: &[&[u8]] = &[
        b"610f043921f86083ef8e28f34acc2f853145469c6ae4f2994670916bb4062a7f",
        b"70fb3c6bd057c6981503138b91292182f07c9a0d5aa1aaf0454c34af4ca746f0",
    ];
    if !checksum.status.success()
        || !pins
            .iter()
            .any(|pin| checksum.stdout.get(..64) == Some(*pin))
    {
        return Err(Error::other("unrecognized dnsmasq init source"));
    }
    dnsmasq_stage::dnsmasq_shell_dependency(&original)
}
#[path = "../src/alternatives_stage.rs"]
mod alternatives_stage;
#[path = "../src/dhcp_hex_stage.rs"]
mod dhcp_hex_stage;
#[path = "../src/iaid_stage.rs"]
mod iaid_stage;
#[path = "../src/netifd_provider_stage.rs"]
mod netifd_provider_stage;
#[path = "../src/network_device_stage.rs"]
mod network_device_stage;

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [rom, exe, out] = args.as_slice() else {
        return Err(Error::other("usage: stage PUBLIC_ROOT AARCH64_ELF NEW_DIR"));
    };
    let defaults = defaults_registry::present_defaults(Path::new(rom))?;
    let units = verify(Path::new(rom), &defaults)?;
    let dnsmasq = dnsmasq_init(Path::new(rom))?;
    let network = iaid_stage::native_iaid(&fs::read_to_string(
        Path::new(rom).join("lib/functions/network.sh"),
    )?)?;
    let network = network_device_stage::patch(&network)?;
    let functions = dhcp_hex_stage::patch(&fs::read_to_string(
        Path::new(rom).join("lib/functions.sh"),
    )?)?;
    let functions = alternatives_stage::patch(&functions)?;
    let elf = fs::read(exe)?;
    if !elf.starts_with(b"\x7fELF\x02\x01") || elf.get(18..20) != Some(&[183, 0]) {
        return Err(Error::other("expected an AArch64 candidate"));
    }
    let out = Path::new(out);
    fs::create_dir(out)?;
    fs::set_permissions(out, fs::Permissions::from_mode(0o700))?;
    fs::create_dir_all(out.join("etc/init.d"))?;
    fs::create_dir_all(out.join("usr/libexec"))?;
    let emit = |name: &str, data: &[u8]| {
        let path = out.join(name.trim_start_matches('/'));
        fs::write(&path, data)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
    };
    emit(PROGRAM, &elf)?;
    fs::create_dir_all(out.join("sbin"))?;
    fs::hard_link(
        out.join(PROGRAM.trim_start_matches('/')),
        out.join("sbin/service"),
    )?;
    fs::hard_link(
        out.join(PROGRAM.trim_start_matches('/')),
        out.join("usr/libexec/owrt-hotplug-dispatch-v1"),
    )?;
    fs::create_dir_all(out.join("sbin"))?;
    fs::hard_link(
        out.join(PROGRAM.trim_start_matches('/')),
        out.join(HOTPLUG.trim_start_matches('/')),
    )?;
    for path in HOTPLUG_HANDLERS {
        let parent = Path::new(path)
            .parent()
            .ok_or_else(|| Error::other("missing hook parent"))?;
        fs::create_dir_all(out.join(parent.strip_prefix("/").map_err(Error::other)?))?;
        emit(path, hotplug_descriptor(path).as_bytes())?;
    }
    fs::create_dir_all(out.join("lib/netifd"))?;
    for name in ["ppp-up", "ppp6-up", "ppp-down"] {
        fs::hard_link(
            out.join(PROGRAM.trim_start_matches('/')),
            out.join("lib/netifd").join(name),
        )?;
    }
    emit(DNSMASQ_INIT, dnsmasq.as_bytes())?;
    fs::create_dir_all(out.join("usr/lib/dnsmasq"))?;
    fs::hard_link(
        out.join(PROGRAM.trim_start_matches('/')),
        out.join("usr/lib/dnsmasq/dhcp-script.sh"),
    )?;
    fs::create_dir_all(out.join("usr/share/udhcpc"))?;
    fs::hard_link(
        out.join(PROGRAM.trim_start_matches('/')),
        out.join("usr/share/udhcpc/default.script"),
    )?;
    fs::hard_link(
        out.join(PROGRAM.trim_start_matches('/')),
        out.join("sbin/led.sh"),
    )?;
    fs::create_dir_all(out.join("lib/functions"))?;
    let network_path = out.join("lib/functions/network.sh");
    fs::write(&network_path, network)?;
    fs::set_permissions(network_path, fs::Permissions::from_mode(0o644))?;
    let functions_path = out.join("lib/functions.sh");
    fs::write(&functions_path, functions)?;
    fs::set_permissions(functions_path, fs::Permissions::from_mode(0o644))?;
    netifd_provider_stage::link(out, &out.join(PROGRAM.trim_start_matches('/')))?;
    fs::create_dir_all(out.join("etc/uci-defaults"))?;
    for hook in defaults {
        let spec = hook.spec();
        emit(spec.path, spec.descriptor(PROGRAM).as_bytes())?;
    }
    emit(
        "/etc/uci-defaults/14_migrate-dhcp-release",
        format!("#!/bin/sh\nexec {PROGRAM} --dhcp-release-default\n").as_bytes(),
    )?;
    emit(
        "/etc/uci-defaults/15_migrate-time-zonename",
        format!("#!/bin/sh\nexec {PROGRAM} --zonename-default\n").as_bytes(),
    )?;
    emit(
        "/etc/uci-defaults/00_uhttpd_ubus",
        format!("#!/bin/sh\nexec {PROGRAM} --uhttpd-ubus-default\n").as_bytes(),
    )?;
    emit(
        "/etc/uci-defaults/50-dnsmasq-migrate-ipset.sh",
        format!("#!/bin/sh\nexec {PROGRAM} --dnsmasq-ipset-default\n").as_bytes(),
    )?;
    emit(
        "/etc/uci-defaults/50-dnsmasq-migrate-resolv-conf-auto.sh",
        format!("#!/bin/sh\nexec {PROGRAM} --dnsmasq-resolver-default\n").as_bytes(),
    )?;
    fs::create_dir_all(out.join("usr/sbin"))?;
    fs::hard_link(
        out.join(PROGRAM.trim_start_matches('/')),
        out.join("usr/sbin/odhcpd-update"),
    )?;
    fs::hard_link(
        out.join(PROGRAM.trim_start_matches('/')),
        out.join("usr/sbin/ntpd-hotplug"),
    )?;
    fs::create_dir_all(out.join("usr/libexec/network"))?;
    fs::hard_link(
        out.join(PROGRAM.trim_start_matches('/')),
        out.join("usr/libexec/network/packet-steering.uc"),
    )?;
    for spec in units {
        emit(&spec.path(), spec.descriptor().as_bytes())?;
        for link in spec.links() {
            println!("{link} -> ../init.d/{}", spec.name);
        }
    }
    Ok(())
}
