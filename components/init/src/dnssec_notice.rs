//! Translate ntpd's first valid stratum into the existing dnsmasq notice.
use crate::wire::{request, service_args};
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;

fn ready_notice(
    action: Option<&OsStr>,
    first_valid: impl FnOnce() -> io::Result<bool>,
    enabled: impl FnOnce() -> bool,
    notify: impl FnOnce(),
) -> io::Result<u8> {
    if action != Some(OsStr::new("stratum")) || !first_valid()? {
        return Ok(0);
    }
    if !enabled() {
        return Ok(1);
    }
    notify();
    Ok(0)
}

fn first_valid(path: &Path) -> io::Result<bool> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            file.write_all(b"ntpd says time is valid\n")?;
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

pub fn run() -> io::Result<u8> {
    ready_notice(
        std::env::var_os("ACTION").as_deref(),
        || first_valid(Path::new("/var/state/dnsmasqsec")),
        || {
            Command::new("/etc/init.d/dnsmasq")
                .arg("enabled")
                .status()
                .is_ok_and(|status| status.success())
        },
        || {
            let mut args = service_args("dnsmasq", None);
            // SIGINT for the supported Linux image; the original used kill -l INT.
            args.msg_u32("signal", 2);
            // The upstream shell logs a failed RPC but its JSON cleanup
            // masks the status; its marker already suppresses later retries.
            if let Err(error) = request("service", "signal", &args) {
                eprintln!("25-dnsmasqsec: {error}");
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn only_first_valid_stratum_can_notify() {
        for (action, first, on, expected) in [
            ("step", true, true, (0, 0)),
            ("stratum", false, true, (0, 1)),
            ("stratum", true, false, (1, 2)),
            ("stratum", true, true, (0, 3)),
        ] {
            let calls = RefCell::new(Vec::new());
            let code = ready_notice(
                Some(OsStr::new(action)),
                || {
                    calls.borrow_mut().push("mark");
                    Ok(first)
                },
                || {
                    calls.borrow_mut().push("enabled");
                    on
                },
                || calls.borrow_mut().push("notify"),
            )
            .unwrap();
            let got = calls.into_inner();
            assert_eq!(got, ["mark", "enabled", "notify"][..expected.1]);
            assert_eq!(code, expected.0);
        }
    }
}
