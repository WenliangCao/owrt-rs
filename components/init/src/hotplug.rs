//! Own selection and ordering; legacy handlers retain their sourced-shell
//! environment until their own packages migrate them.
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::catalog::{
    DNSSEC_NOTICE, FIREWALL_NOTICE, LED_NOTICE, NET_SYSCTL, NETSTATE, WIFI_DETECT,
};
use crate::catalog::{HOTPLUG, HOTPLUG_HANDLERS, HOTPLUG_SWITCH, hotplug_descriptor};

const PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

fn handlers(root: &Path, category: &OsStr) -> io::Result<Vec<PathBuf>> {
    if Path::new(category).file_name() != Some(category) {
        return Ok(Vec::new());
    }
    let entries = match fs::read_dir(root.join(category)) {
        Ok(entries) => entries,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(e) => return Err(e),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_name().as_encoded_bytes().starts_with(b".") {
            paths.push(entry.path());
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

fn device_name(devpath: &OsStr) -> &OsStr {
    // Match shell suffix extraction, including an empty final component.
    OsStr::from_bytes(
        devpath
            .as_bytes()
            .rsplit(|b| *b == b'/')
            .next()
            .unwrap_or(&[]),
    )
}

fn native_descriptor(script: &Path) -> bool {
    script.to_str().is_some_and(|path| {
        if !HOTPLUG_HANDLERS.contains(&path) || !script.is_file() {
            return false;
        }
        let expected = hotplug_descriptor(path);
        let mut got = Vec::new();
        fs::File::open(script)
            .and_then(|file| file.take(expected.len() as u64 + 1).read_to_end(&mut got))
            .is_ok_and(|_| got == expected.as_bytes())
    })
}

// procd's C body for `hotplug.*.call`: no positional parameters and no
// variable of ours, so a caller's `script=` entry reaches the hook. The
// path is quoted rather than spliced in raw.
fn legacy_body(functions: &str, script: &OsStr) -> OsString {
    let mut body = format!(". {functions}\n. '").into_bytes();
    for &b in script.as_bytes() {
        if b == b'\'' {
            body.extend_from_slice(b"'\\''");
        } else {
            body.push(b);
        }
    }
    body.extend_from_slice(b"'\n");
    OsString::from_vec(body)
}

// Entry invoked by procd's ubus worker; keep its sanitized environment and
// lifetime. Legacy children replace this launcher rather than adding a waiter.
pub fn run_one(path: &OsStr) -> io::Result<u8> {
    use std::os::unix::process::CommandExt;
    if native_descriptor(Path::new(path)) {
        return handler(path);
    }
    Err(Command::new("/bin/sh")
        .arg("-c")
        .arg(legacy_body("/lib/functions.sh", path))
        .exec())
}

pub fn run(args: impl Iterator<Item = OsString>) -> io::Result<u8> {
    let args: Vec<_> = args.collect();
    let Some(category) = args.first() else {
        return Ok(0);
    };
    let devpath = std::env::var_os("DEVPATH").unwrap_or_default();
    let mut result = 0;
    for script in handlers(Path::new("/etc/hotplug.d"), category)? {
        if !script.is_file() {
            result = 1;
            continue;
        }
        let mut command = if native_descriptor(&script) {
            let mut native = Command::new(crate::catalog::PROGRAM);
            native.arg(HOTPLUG_SWITCH).arg(script);
            native
        } else {
            // Preserve source semantics for externally installed hooks. Stock
            // hotplug-call's loop variable is `script`, so hooks see it set.
            let mut legacy = Command::new("/bin/sh");
            legacy
                .arg("-c")
                .arg("script=$1; shift; . /lib/functions.sh; . \"$script\"")
                .arg(HOTPLUG)
                .arg(script);
            legacy
        };
        let status = command
            .args(&args)
            .env("HOTPLUG_TYPE", category)
            .env("PATH", PATH)
            .env("LOGNAME", "root")
            .env("USER", "root")
            .env("DEVICENAME", device_name(&devpath))
            .status()?;
        result = status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)) as u8;
    }
    Ok(result)
}

pub fn handler(path: &OsStr) -> io::Result<u8> {
    match path.to_str() {
        Some(NETSTATE) => Ok(crate::netstate::run()),
        Some(WIFI_DETECT) => Ok(crate::wifi_notice::run()),
        Some(NET_SYSCTL) => crate::boot::sysctl::apply_interface(),
        Some(FIREWALL_NOTICE) => crate::firewall_notice::run(),
        Some(LED_NOTICE) => led_notice(),
        Some(DNSSEC_NOTICE) => crate::dnssec_notice::run(),
        _ => Err(io::Error::other("unknown native hotplug handler")),
    }
}

pub fn led_notice() -> io::Result<u8> {
    if std::env::var_os("ACTION").as_deref() != Some(OsStr::new("add")) {
        return Ok(1);
    }
    crate::boot::status(
        Command::new("/etc/init.d/led")
            .arg("start")
            .arg(std::env::var_os("DEVICENAME").unwrap_or_default()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_non_category_paths_and_preserves_a_trailing_separator() {
        for category in ["", ".", "..", "net/../iface", "/iface"] {
            assert!(
                handlers(Path::new("/nonexistent"), OsStr::new(category))
                    .unwrap()
                    .is_empty()
            );
        }
        assert_eq!(device_name(OsStr::new("/dev/x")), "x");
        assert_eq!(device_name(OsStr::new("/dev/x/")), "");
    }

    #[test]
    fn procd_hook_fallback_keeps_the_callers_script_variable() {
        let dir = std::env::temp_dir().join(format!(
            "init-hook-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let functions = dir.join("functions.sh");
        fs::write(&functions, "loaded=1\n").unwrap();
        let hook = dir.join("it's a hook");
        fs::write(
            &hook,
            "printf '%s|%s|%s|%s' \"$script\" \"$#\" \"$0\" \"$loaded\"\n",
        )
        .unwrap();
        let output = Command::new("/bin/sh")
            .arg("-c")
            .arg(legacy_body(functions.to_str().unwrap(), hook.as_os_str()))
            .env_clear()
            .env("script", "requested-job")
            .output()
            .unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"requested-job|0|/bin/sh|1");
    }
}
