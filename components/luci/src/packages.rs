//! The independently ACL'd LuCI software helper. Only this argv[0] entry
//! interprets package vocabulary; CGI request fields never select an applet.
mod legacy;
mod transaction;

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

pub const ENTRY: &str = "/usr/libexec/package-manager-call";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Manager {
    Apk,
    Opkg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Query {
    Installed,
    Available,
}

enum Request {
    List(Query),
    Change(Command),
    Reviewed(Command, crate::staging::Slot, String),
}

impl Manager {
    pub(crate) fn current() -> Self {
        if Path::new(Self::Apk.executable()).is_file() {
            Self::Apk
        } else {
            Self::Opkg
        }
    }
    pub(crate) fn upload(self) -> crate::staging::Slot {
        match self {
            Self::Apk => crate::staging::Slot::Apk,
            Self::Opkg => crate::staging::Slot::Ipk,
        }
    }
    fn executable(self) -> &'static str {
        match self {
            Self::Apk => "/usr/bin/apk",
            Self::Opkg if Path::new("/bin/opkg").is_file() => "/bin/opkg",
            Self::Opkg => "/usr/bin/opkg",
        }
    }

    fn parse(self, mut args: impl Iterator<Item = OsString>) -> Option<Request> {
        let verb = match args.next()?.to_str()? {
            "list-installed" => return Some(Request::List(Query::Installed)),
            "list-available" => return Some(Request::List(Query::Available)),
            "install" if self == Self::Apk => "add",
            "remove" if self == Self::Apk => "del",
            "install" => "install",
            "remove" => "remove",
            "update" => "update",
            "upgrade" => "upgrade",
            _ => return None,
        };
        let mut cmd = Command::new(self.executable());
        let mut operands = args.peekable();
        // The UI hands off the digest of the exact upload the user
        // reviewed. A reserved internal switch never reaches apk/opkg.
        if let Some(arg) = operands.next_if(|v| v.as_encoded_bytes().starts_with(b"--luci-upload="))
        {
            let sha = arg.to_str()?.strip_prefix("--luci-upload=")?;
            let slot = self.upload();
            if !matches!(verb, "add" | "install")
                || sha.len() != 64
                || !sha.bytes().all(|b| b.is_ascii_hexdigit())
                || operands.next()?.to_str()? != slot.path()
                || operands.next().is_some()
            {
                return None;
            }
            cmd.arg(verb).arg(slot.path());
            return Some(Request::Reviewed(cmd, slot, sha.to_owned()));
        }
        while let Some(arg) = operands.next_if(|s| s.as_encoded_bytes().starts_with(b"-")) {
            // Preserve the caller's option order. APK removal already
            // drops unused dependencies; --autoremove is not an apk flag.
            match (self, arg.to_str()) {
                (Self::Apk, Some("--force-removal-of-dependent-packages")) => cmd.arg("-r"),
                (Self::Opkg, Some("--autoremove" | "--force-removal-of-dependent-packages"))
                | (_, Some("--force-overwrite")) => cmd.arg(arg),
                _ => continue,
            };
        }
        cmd.arg(verb);
        for pkg in operands {
            // The software page sends all switches before its package list.
            // Do not re-open the option grammar in the middle of the list.
            if pkg.as_encoded_bytes().starts_with(b"-") {
                return None;
            }
            cmd.arg(pkg);
        }
        Some(Request::Change(cmd))
    }
}

fn query(which: Query) -> Command {
    let mut cmd = Command::new(Manager::Apk.executable());
    cmd.args(["query", "--fields", "all", "--format", "json"]);
    match which {
        Query::Installed => cmd.args(["--installed", "--from", "system"]),
        Query::Available => cmd.arg("--available"),
    };
    cmd.arg("*").stderr(Stdio::null());
    cmd
}

pub fn run(args: impl Iterator<Item = OsString>) -> io::Result<ExitCode> {
    let manager = Manager::current();
    match manager.parse(args) {
        // No parent process, second copy of the index, or JSON re-encoding.
        Some(Request::List(which)) if manager == Manager::Apk => Err(query(which).exec()),
        Some(Request::List(which)) => legacy::list(which),
        Some(Request::Change(cmd)) => transaction::run(cmd, None),
        Some(Request::Reviewed(cmd, slot, sha)) => transaction::run(cmd, Some((slot, &sha))),
        None => {
            writeln!(
                io::stderr().lock(),
                "Usage: {ENTRY} {{list-installed|list-available|update}}\n       {ENTRY} {{install|upgrade|remove}} pkg[ pkg...]"
            )?;
            Ok(ExitCode::FAILURE)
        }
    }
}

pub(crate) fn upload_lock() -> io::Result<std::fs::File> {
    transaction::acquire(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn command(m: Manager, args: &[&str]) -> Command {
        let Some(Request::Change(cmd)) = m.parse(args.iter().map(OsString::from)) else {
            panic!("expected a change")
        };
        cmd
    }

    #[test]
    fn flags_keep_order_and_operands_are_not_split() {
        let input = [
            "remove",
            "--autoremove",
            "--ignore",
            "--force-removal-of-dependent-packages",
            "--force-overwrite",
            "two words",
            "pkg=3",
        ];
        for (manager, expected) in [
            (
                Manager::Apk,
                &["-r", "--force-overwrite", "del", "two words", "pkg=3"][..],
            ),
            (
                Manager::Opkg,
                &[
                    "--autoremove",
                    "--force-removal-of-dependent-packages",
                    "--force-overwrite",
                    "remove",
                    "two words",
                    "pkg=3",
                ][..],
            ),
        ] {
            assert!(
                command(manager, &input)
                    .get_args()
                    .eq(expected.iter().map(OsStr::new))
            );
            assert!(
                manager
                    .parse(
                        ["install", "sample", "--late"]
                            .into_iter()
                            .map(OsString::from)
                    )
                    .is_none()
            );
            assert!(
                manager
                    .parse(["arbitrary"].into_iter().map(OsString::from))
                    .is_none()
            );
        }
    }

    #[test]
    fn internal_digest_is_bound_to_one_named_upload_and_no_other_action() {
        let tag = format!("--luci-upload={}", "f".repeat(64));
        let parse = |args: &[&str]| Manager::Apk.parse(args.iter().map(OsString::from));
        let Some(Request::Reviewed(cmd, _, _)) = parse(&["install", &tag, "/tmp/upload.apk"])
        else {
            panic!("reviewed install");
        };
        assert!(cmd.get_args().eq(["add", "/tmp/upload.apk"]));
        for args in [
            vec!["remove", &tag, "/tmp/upload.apk"],
            vec!["install", &tag, "/tmp/other.apk"],
            vec!["install", &tag, "/tmp/upload.apk", "extra"],
            vec!["install", "--luci-upload=bad", "/tmp/upload.apk"],
        ] {
            assert!(parse(&args).is_none());
        }
    }

    #[test]
    fn apk_indexes_use_one_literal_wildcard() {
        for which in [Query::Installed, Query::Available] {
            let command = query(which);
            let words = command.get_args().collect::<Vec<_>>();
            assert_eq!(words.last().copied(), Some(OsStr::new("*")));
            assert_eq!(
                words.contains(&OsStr::new("system")),
                which == Query::Installed
            );
        }
    }
}
