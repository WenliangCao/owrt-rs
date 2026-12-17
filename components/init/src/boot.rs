//! Direct operations do not create procd instances. In particular, a
//! shutdown-only unit is not a service with a low start priority.

mod clock;
pub(crate) mod sysctl;

use crate::{Operation, Unit, help, led};
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::process::Command;

pub(crate) fn status(command: &mut Command) -> io::Result<u8> {
    let result = command.status()?;
    Ok(result
        .code()
        .unwrap_or_else(|| 128 + result.signal().unwrap_or(0)) as u8)
}

pub(super) fn run(
    task: Operation,
    script: &str,
    action: &str,
    which: Option<&str>,
) -> io::Result<u8> {
    use Operation::*;
    match (task, action) {
        (Led, _) => led::run(script, action, which),
        (Sysfixtime, "boot") => clock::boot(),
        (Sysfixtime, "start") => clock::load(),
        (Sysfixtime, "stop" | "shutdown") => clock::save(),
        (Sysfixtime, "restart" | "reload") => {
            let _ = clock::save();
            clock::load()
        }
        (Sysctl, "boot" | "start" | "reload" | "restart") => sysctl::apply(),
        (Umount, "shutdown" | "stop") => {
            rustix::fs::sync();
            status(Command::new("/bin/umount").args(["-a", "-d", "-r"]))
        }
        // The shutdown unit overrides restart with a no-op; reload must
        // not expand to stop + start and unmount a live system.
        (Umount, "boot" | "start" | "restart" | "reload")
        | (Sysctl, "stop" | "shutdown")
        | (_, "depends") => Ok(0),
        _ => {
            help(script, Unit::Once(task));
            Ok(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::catalog::UNITS;

    #[test]
    fn shutdown_only_is_not_early_start() {
        for (name, lines, links) in [
            ("umount", "STOP=90\n", &["K90umount"][..]),
            (
                "sysfixtime",
                "START=00\nSTOP=90\n",
                &["S00sysfixtime", "K90sysfixtime"][..],
            ),
            ("sysctl", "START=11\n", &["S11sysctl"][..]),
        ] {
            let spec = UNITS.iter().find(|s| s.name == name).unwrap();
            assert_eq!(
                spec.descriptor(),
                format!("#!/usr/libexec/owrt-init\n{lines}")
            );
            assert!(spec.links().eq(links.iter().copied()));
        }
    }
}
