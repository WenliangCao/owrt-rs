//! Native OpenWrt boot storage. No privileged daemon, persistent cache,
//! host mount namespace setup, automatic formatting, or library ABI shim.
#![forbid(unsafe_code)]

mod boot;
mod discover;
mod media;
mod mounts;
mod reset;
mod tree;

use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use rustix::fs::{self, FlockOperation, Mode, OFlags};

const DEFAULT: &str = "rootfs_data";
const STAGE: &str = "/tmp/overlay";
const OVERLAY: &str = "/overlay";
const RAM: &str = "/tmp/root";

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn require(condition: bool, reason: &'static str) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(invalid(reason))
    }
}

/// Procfs and sysfs do not report the size of their contents reliably.
/// Never interpret a prefix of a truncated snapshot as a negative result.
fn read(path: impl AsRef<Path>, limit: u64) -> io::Result<String> {
    read_reserved(path, limit, 0)
}

fn read_reserved(path: impl AsRef<Path>, limit: u64, initial: usize) -> io::Result<String> {
    let mut text = String::with_capacity(initial);
    File::open(path)?
        .take(limit + 1)
        .read_to_string(&mut text)?;
    require(
        text.len() as u64 <= limit && !text.contains('\0'),
        "invalid or oversized metadata",
    )?;
    Ok(text)
}

fn log(message: std::fmt::Arguments<'_>) {
    // Preinit and recovery can run without a working stderr or syslog.
    let _ = writeln!(io::stderr().lock(), "{message}");
}

/// Mount and reset commands share one lock across pivot: the tmpfs and
/// its open inode move together to the new root. No sentinel to clean up
/// on SIGKILL and no writable lock file selected by an untrusted process.
fn exclusive() -> io::Result<File> {
    require(rustix::process::geteuid().is_root(), "root required")?;
    let tmp = File::from(fs::open(
        "/tmp",
        OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY,
        Mode::empty(),
    )?);
    fs::flock(&tmp, FlockOperation::NonBlockingLockExclusive)?;
    Ok(tmp)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entry {
    Mount,
    Reset,
    Alias,
    Mark,
}

impl Entry {
    fn parse(name: &[u8]) -> Option<Self> {
        match name.rsplit(|c| *c == b'/').next()? {
            b"mount_root" => Some(Self::Mount),
            b"factoryreset" => Some(Self::Reset),
            b"jffs2reset" => Some(Self::Alias),
            b"jffs2mark" => Some(Self::Mark),
            _ => None,
        }
    }
}

/// Exact basename dispatch, also usable by an independently built multicall ELF.
pub fn is_applet(path: &[u8]) -> bool {
    Entry::parse(path).is_some()
}

fn mount_root(args: &[&[u8]]) -> io::Result<()> {
    match args.first().copied().unwrap_or(b"start") {
        b"stop" => require(std::env::var_os("SHUTDOWN").is_some(), "not shutting down"),
        b"start" => {
            require(
                std::env::var_os("PREINIT").is_some() || Path::new("/tmp/.preinit").try_exists()?,
                "not in preinit",
            )?;
            let options = args.get(1).map(|s| CString::new(*s)).transpose()?;
            let _guard = exclusive()?;
            boot::start(options.as_deref().unwrap_or(c""))
        }
        b"ram" => {
            let _guard = exclusive()?;
            boot::ram()
        }
        b"done" => {
            let _guard = exclusive()?;
            boot::done()
        }
        _ => Err(invalid("unknown mount_root operation")),
    }
}

fn command(args: &[&[u8]]) -> io::Result<()> {
    let (name, args) = args
        .split_first()
        .ok_or_else(|| invalid("missing applet"))?;
    let entry = Entry::parse(name).ok_or_else(|| invalid("unknown applet"))?;
    if entry == Entry::Mount {
        return mount_root(args);
    }
    if entry == Entry::Alias {
        log(format_args!(
            "jffs2reset will be deprected, please use factoryreset going forward"
        ));
    }
    let intent = reset::Intent::confirm(entry, args, reset::Answer)?;
    let _guard = exclusive()?;
    reset::authorize(intent)
}

/// Run one installed applet with its unmodified argv, including argv[0].
/// Returns 0 on success and 255 on refusal or failure. Retains the upstream
/// lowercase prompt, -y opt-in and explicit -r reboot request.
pub fn run(args: &[&[u8]]) -> u8 {
    match command(args) {
        Ok(()) => 0,
        Err(e) => {
            log(format_args!("fstools: {e}"));
            255
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_applets_are_dispatched() {
        for name in [
            b"mount_root".as_slice(),
            b"factoryreset",
            b"jffs2reset",
            b"jffs2mark",
        ] {
            assert!(is_applet(name));
            assert!(is_applet(&[b"/sbin/".as_slice(), name].concat()));
            assert!(!is_applet(&[name, b"1"].concat()));
        }
        for name in [
            b"uci".as_slice(),
            b"",
            b"mount",
            b"fstools-rs",
            b"firstboot",
            b"/sbin/",
        ] {
            assert!(!is_applet(name));
        }
    }
}
