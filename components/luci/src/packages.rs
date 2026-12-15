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
enum Manager {
    Apk,
    Opkg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Query {
    Installed,
    Available,
}

#[derive(Debug)]
enum Request {
    List(Query),
    Change(Command),
}

impl Manager {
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
    let manager = if Path::new(Manager::Apk.executable()).is_file() {
        Manager::Apk
    } else {
        Manager::Opkg
    };
    match manager.parse(args) {
        // No parent process, second copy of the index, or JSON re-encoding.
        Some(Request::List(which)) if manager == Manager::Apk => Err(query(which).exec()),
        Some(Request::List(which)) => legacy::list(which),
        Some(Request::Change(cmd)) => transaction::run(cmd),
        None => {
            writeln!(
                io::stderr().lock(),
                "Usage: {ENTRY} {{list-installed|list-available|update}}\n       {ENTRY} {{install|upgrade|remove}} pkg[ pkg...]"
            )?;
            Ok(ExitCode::FAILURE)
        }
    }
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
