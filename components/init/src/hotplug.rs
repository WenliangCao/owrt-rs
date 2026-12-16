//! Own selection and ordering; legacy handlers retain their sourced-shell
//! environment until their own packages migrate them.
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const WIFI_DETECT: &str = "/etc/hotplug.d/ieee80211/10-wifi-detect";
pub const NET_SYSCTL: &str = "/etc/hotplug.d/net/00-sysctl";
pub const NETSTATE: &str = "/etc/hotplug.d/iface/00-netstate";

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
        let mut command = if matches!(script.to_str(), Some(NETSTATE | WIFI_DETECT | NET_SYSCTL))
            && fs::metadata(crate::catalog::PROGRAM)
                .and_then(|exe| fs::metadata(&script).map(|file| (exe, file)))
                .is_ok_and(|(exe, file)| (exe.dev(), exe.ino()) == (file.dev(), file.ino()))
        {
            Command::new(script)
        } else {
            // Preserve source semantics for externally installed hooks.
            let mut legacy = Command::new("/bin/sh");
            legacy
                .arg("-c")
                .arg("script=$1; shift; . /lib/functions.sh; . \"$script\"")
                .arg("/sbin/hotplug-call")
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
}
