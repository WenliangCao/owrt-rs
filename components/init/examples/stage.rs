//! Emit an overlay ONLY into a new directory. Never change rc.d selection.

#![forbid(unsafe_code)]

#[path = "../src/catalog.rs"]
mod catalog;

use catalog::{PROGRAM, UNITS};
use std::fs;
use std::io::{self, Error, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

// Trusted, public, extracted roots only. Pin the actual bodies, not just
// START and STOP: different scripts can share all their metadata.
fn verify(rom: &Path) -> io::Result<Vec<catalog::Spec>> {
    let source = include_str!("originals.sha256");
    let mut files = String::new();
    let mut check = |path: &str| -> io::Result<()> {
        let path = path.trim_start_matches('/');
        let line = source
            .lines()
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
    check("etc/uci-defaults/50-migrate-rpcd-ubus-sock.sh")?;
    check("etc/uci-defaults/11_network-migrate-bridges")?;
    check("lib/functions/network.sh")?;
    check("etc/uci-defaults/12_network-generate-ula")?;
    check("etc/uci-defaults/14_network-generate-duid")?;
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

const IAID_ORIGINAL: &str = r#"__iaid=$(printf '%s' "$2" | md5sum | cut -c 1-8)"#;
const IAID_NATIVE: &str = r#"__iaid=$(/usr/libexec/owrt-init --dhcp-iaid "$2") || return"#;

fn native_iaid(original: &str) -> io::Result<String> {
    if original.matches(IAID_ORIGINAL).count() != 1 {
        return Err(Error::other("unexpected IAID implementation"));
    }
    Ok(original.replacen(IAID_ORIGINAL, IAID_NATIVE, 1))
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [rom, exe, out] = args.as_slice() else {
        return Err(Error::other("usage: stage PUBLIC_ROOT AARCH64_ELF NEW_DIR"));
    };
    let units = verify(Path::new(rom))?;
    let network = native_iaid(&fs::read_to_string(
        Path::new(rom).join("lib/functions/network.sh"),
    )?)?;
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
    fs::create_dir_all(out.join("lib/functions"))?;
    let network_path = out.join("lib/functions/network.sh");
    fs::write(&network_path, network)?;
    fs::set_permissions(network_path, fs::Permissions::from_mode(0o644))?;
    fs::create_dir_all(out.join("etc/uci-defaults"))?;
    for (name, action) in [
        ("11_network-migrate-bridges", "--bridge-default"),
        ("12_network-generate-ula", "--network-ula-default"),
        ("14_network-generate-duid", "--network-duid-default"),
    ] {
        emit(
            &format!("/etc/uci-defaults/{name}"),
            format!("#!/bin/sh\nexec {PROGRAM} {action}\n").as_bytes(),
        )?;
    }
    emit(
        "/etc/uci-defaults/50-migrate-rpcd-ubus-sock.sh",
        format!("#!/bin/sh\nexec {PROGRAM} --rpcd-socket-default\n").as_bytes(),
    )?;
    fs::create_dir_all(out.join("usr/sbin"))?;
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

#[cfg(test)]
mod iaid_stage_test {
    use super::*;

    #[test]
    fn only_the_pinned_query_body_changes() -> io::Result<()> {
        let input = format!("before\n\t{IAID_ORIGINAL}\n\n\texport \"$1=$__iaid\"\nafter\n");
        assert_eq!(
            native_iaid(&input)?.replace(IAID_NATIVE, IAID_ORIGINAL),
            input
        );
        assert!(native_iaid("missing").is_err());
        assert!(native_iaid(&format!("{input}{input}")).is_err());
        Ok(())
    }
}
