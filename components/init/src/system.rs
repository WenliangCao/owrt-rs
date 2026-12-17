//! Apply one validated system snapshot, and register it separately.
//! A system reload does not recreate a procd service.

use crate::config::{get, load};
use crate::wire::{Registration, Schema};
use std::fs::{self, OpenOptions};
use std::io::{self, Error, ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const SYSTEM: Schema = Schema {
    package: "system",
    section: "system",
    fields: &[
        "hostname:string:OpenWrt",
        "conloglevel:uinteger",
        "buffersize:uinteger",
        "timezone:string:GMT0",
        "zonename:string:UTC",
    ],
};

fn remove_existing(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn timezone(tmp: &Path, zones: &Path, name: &str, posix: &str) -> io::Result<()> {
    let relative = name.replace(' ', "_");
    if Path::new(&relative)
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(Error::other("invalid zone path"));
    }
    let source = zones.join(relative);
    let link = tmp.join("localtime");
    let tz = tmp.join("TZ");
    let new = tmp.join(format!(".owrt-zone-{}", std::process::id()));
    if !name.is_empty() && source.is_file() {
        symlink(source, &new)?;
        replace(&new, &link)?;
        remove_existing(&tz)
    } else {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&new)?;
        if let Err(e) = writeln!(f, "{posix}") {
            let _ = fs::remove_file(&new);
            return Err(e);
        }
        drop(f);
        replace(&new, &tz)?;
        // Do not keep a stale zoneinfo link after removing the package.
        if fs::read_link(&link).is_ok_and(|p| p.starts_with(zones)) {
            remove_existing(&link)?;
        }
        Ok(())
    }
}

fn replace(temp: &Path, target: &Path) -> io::Result<()> {
    if let Err(e) = fs::rename(temp, target) {
        let _ = fs::remove_file(temp);
        return Err(e);
    }
    Ok(())
}

pub fn apply() -> io::Result<()> {
    for s in load("system")?.iter().filter(|s| s.ty == "system") {
        let Some(values) = SYSTEM.values(Some(s)) else {
            println!("validation failed");
            continue;
        };
        let hostname = values.get("hostname");
        writeln!(
            OpenOptions::new()
                .write(true)
                .open("/proc/sys/kernel/hostname")?,
            "{hostname}"
        )?;
        let level = values.get("conloglevel");
        let size = values.get("buffersize");
        if !level.is_empty() || !size.is_empty() {
            let mut cmd = Command::new("/bin/dmesg");
            if !level.is_empty() {
                cmd.args(["-n", level]);
            }
            if !size.is_empty() {
                cmd.args(["-s", size]);
            }
            if !cmd.status()?.success() {
                return Err(Error::other("dmesg configuration failed"));
            }
        }
        timezone(
            Path::new("/tmp"),
            Path::new("/usr/share/zoneinfo"),
            values.get("zonename"),
            values.get("timezone"),
        )?;
        if !Command::new("/sbin/hwclock")
            .args(["-u", "--systz"])
            .status()?
            .success()
        {
            return Err(Error::other("kernel timezone update failed"));
        }
    }
    Ok(())
}

pub fn system(r: &mut Registration) -> io::Result<()> {
    apply()?;
    r.reload(&["system"]);
    r.validator(&SYSTEM);
    Ok(())
}

fn pin_dir(pin: &str) -> io::Result<(PathBuf, bool)> {
    if pin.is_empty() || pin == "." || pin == ".." || pin.contains('/') || pin.contains('\0') {
        return Err(Error::other("invalid GPIO identifier"));
    }
    let numeric = pin.bytes().all(|c| c.is_ascii_digit());
    let name = if numeric {
        format!("gpio{pin}")
    } else {
        pin.to_owned()
    };
    Ok((Path::new("/sys/class/gpio").join(name), numeric))
}

pub fn gpio(r: &mut Registration) -> io::Result<()> {
    r.reload(&["system"]);
    if !Path::new("/sys/class/gpio").is_dir() {
        return Ok(());
    }
    for sec in load("system")?.iter().filter(|s| s.ty == "gpio_switch") {
        let pin = get(Some(sec), "gpio_pin", "");
        if pin.is_empty() {
            eprintln!("Skipping gpio_switch due to missing gpio_pin");
            continue;
        }
        let (dir, numeric) = pin_dir(pin)?;
        if !dir.is_dir() {
            if !numeric {
                continue;
            }
            writeln!(
                OpenOptions::new()
                    .write(true)
                    .open("/sys/class/gpio/export")?,
                "{pin}"
            )?;
            if !dir.is_dir() {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        let high = get(Some(sec), "value", "0") != "0";
        let (file, value) = if numeric && dir.join("direction").exists() {
            ("direction", if high { "high" } else { "low" })
        } else {
            ("value", if high { "1" } else { "0" })
        };
        writeln!(
            OpenOptions::new().write(true).open(dir.join(file))?,
            "{value}"
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timezone_file_never_follows_the_old_target() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("owrt-tz-{}", std::process::id()));
        fs::create_dir(&root)?;
        let zones = root.join("zones");
        fs::create_dir(&zones)?;
        let other = root.join("kept");
        fs::write(&other, b"keep")?;
        symlink(&other, root.join("TZ"))?;
        timezone(&root, &zones, "UTC", "GMT0")?;
        assert_eq!(fs::read(&other)?, b"keep");
        assert_eq!(fs::read(root.join("TZ"))?, b"GMT0\n");
        fs::write(zones.join("New_York"), b"zone")?;
        timezone(&root, &zones, "New York", "other")?;
        assert_eq!(
            fs::read_link(root.join("localtime"))?,
            zones.join("New_York")
        );
        assert!(!root.join("TZ").exists());
        assert!(timezone(&root, &zones, "../kept", "UTC").is_err());
        timezone(&root, &zones, "UTC", "GMT0")?;
        assert!(!root.join("localtime").is_symlink());
        fs::remove_dir_all(&root)
    }
    #[test]
    fn gpio_identifier_stays_within_one_component() {
        for n in ["..", "/dev/null", "a/value", ""] {
            assert!(pin_dir(n).is_err());
        }
        assert_eq!(
            pin_dir("3").unwrap(),
            (PathBuf::from("/sys/class/gpio/gpio3"), true)
        );
        assert_eq!(
            pin_dir("status_led").unwrap(),
            (PathBuf::from("/sys/class/gpio/status_led"), false)
        );
    }
}
