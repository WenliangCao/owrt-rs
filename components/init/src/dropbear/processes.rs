//! Two explicit administrative operations, never part of stop/reload.
//! Do not signal by PID alone, or confuse multicall tools with the daemon.
use super::PROGRAM;
use rustix::{
    fs::{Mode, OFlags, open},
    process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal},
};
use std::{
    collections::BTreeSet,
    fs::{self, File, Metadata},
    io::{self, Error, Read},
    os::unix::fs::MetadataExt,
};

fn parent(stat: &[u8]) -> Option<i32> {
    // comm may contain spaces, newlines and closing parentheses.
    let end = stat.iter().rposition(|&c| c == b')')?;
    let rest = std::str::from_utf8(&stat[end + 1..]).ok()?;
    rest.split_ascii_whitespace()
        .nth(1)?
        .parse()
        .ok()
        .filter(|&p| p >= 0)
}

fn parent_of(pid: i32) -> io::Result<i32> {
    parent(&fs::read(format!("/proc/{pid}/stat"))?)
        .ok_or_else(|| Error::other("invalid process parent"))
}

fn ancestors(
    mut pid: i32,
    mut ppid: impl FnMut(i32) -> io::Result<i32>,
) -> io::Result<BTreeSet<i32>> {
    let mut protected = BTreeSet::new();
    while pid != 0 {
        if !protected.insert(pid) {
            return Err(Error::other("unstable caller ancestry"));
        }
        pid = ppid(pid)?;
    }
    Ok(protected)
}

fn server_pid(text: &str) -> io::Result<i32> {
    let raw = text.trim_ascii();
    raw.parse::<i32>()
        .ok()
        .filter(|&n| n > 1 && raw.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| Error::other("invalid server PID"))
}

fn masters() -> io::Result<BTreeSet<i32>> {
    let dir = "/var/run";
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != 0 || meta.mode() & 0o022 != 0 {
        return Err(Error::other("untrusted PID directory"));
    }
    let mut pids = BTreeSet::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let bytes = name.as_encoded_bytes();
        if !bytes.starts_with(b"dropbear.") || !bytes.ends_with(b".pid") {
            continue;
        }
        let fd = File::from(open(
            entry.path(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        )?);
        let meta = fd.metadata()?;
        // A positive Linux PID fits in ten digits plus a newline.
        if !meta.is_file()
            || meta.uid() != 0
            || meta.mode() & 0o022 != 0
            || meta.nlink() != 1
            || meta.len() > 11
        {
            return Err(Error::other("untrusted server PID file"));
        }
        let mut text = String::new();
        fd.take(12).read_to_string(&mut text)?;
        pids.insert(server_pid(&text)?);
    }
    Ok(pids)
}

fn daemon(pid: i32, expected: &Metadata) -> io::Result<bool> {
    let exe = fs::metadata(format!("/proc/{pid}/exe"))?;
    if exe.dev() != expected.dev() || exe.ino() != expected.ino() {
        return Ok(false);
    }
    // Only inspect argv[0], never a command line substring or user arguments.
    let mut buf = [0; PROGRAM.len() + 1];
    let mut cmd = File::open(format!("/proc/{pid}/cmdline"))?;
    let n = cmd.read(&mut buf)?;
    Ok(applet(&buf[..n]))
}

fn applet(prefix: &[u8]) -> bool {
    prefix
        .strip_prefix(PROGRAM.as_bytes())
        .is_some_and(|r| r.starts_with(&[0]))
        || prefix.starts_with(b"dropbear\0")
}

struct Clients<'a> {
    script: &'a str,
    protected: BTreeSet<i32>,
    servers: BTreeSet<i32>,
}
impl Clients<'_> {
    fn selected(&self, pid: i32, ppid: i32) -> bool {
        !self.protected.contains(&pid)
            && !self.servers.contains(&pid)
            && self.servers.contains(&ppid)
    }
}

fn signal(clients: Option<Clients<'_>>) -> io::Result<u8> {
    let expected = fs::metadata(PROGRAM)?;
    let mut sent = false;
    for entry in fs::read_dir("/proc")? {
        let name = entry?.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.parse::<i32>().ok())
            .filter(|&n| n > 1)
        else {
            continue;
        };
        // Recheck the image after obtaining a stable reference. Kernel
        // threads, processes that exited and unreadable images are skipped.
        if !daemon(pid, &expected).unwrap_or(false) {
            continue;
        }
        let Some(id) = Pid::from_raw(pid) else {
            continue;
        };
        let handle = match pidfd_open(id, PidfdFlags::empty()) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::SRCH) => continue,
            Err(e) => return Err(e.into()),
        };
        if !daemon(pid, &expected).unwrap_or(false) {
            continue;
        }
        let action = if let Some(filter) = &clients {
            let Ok(ppid) = parent_of(pid) else { continue };
            if !filter.selected(pid, ppid) || !daemon(ppid, &expected).unwrap_or(false) {
                continue;
            }
            println!("{}: Killing {pid}...", filter.script);
            Signal::KILL
        } else {
            Signal::TERM
        };
        match pidfd_send_signal(&handle, action) {
            Ok(()) => sent = true,
            Err(rustix::io::Errno::SRCH) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    // killall reports failure when no daemon existed; killclients does not.
    Ok(u8::from(!sent && clients.is_none()))
}

pub fn shutdown() -> io::Result<u8> {
    signal(None)
}

pub fn kill_clients(script: &str) -> io::Result<u8> {
    let protected = ancestors(std::process::id() as i32, parent_of)?;
    let servers = masters()?;
    if servers.is_empty() {
        return Ok(0);
    }
    signal(Some(Clients {
        script,
        protected,
        servers,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_select_servers_the_caller_or_unidentified_processes() {
        let protected = ancestors(30, |pid| {
            Ok(match pid {
                30 => 20,
                20 => 10,
                10 => 1,
                _ => 0,
            })
        })
        .unwrap();
        let c = Clients {
            script: "fixture",
            protected,
            servers: BTreeSet::from([10, 11]),
        };
        for (pid, ppid) in [(10, 1), (11, 10), (20, 10), (30, 10), (51, 1), (55, 111)] {
            assert!(!c.selected(pid, ppid));
        }
        assert!(c.selected(18, 10));
        assert!(c.selected(19, 11));
        assert!(ancestors(30, Ok).is_err());
    }
    #[test]
    fn process_name_and_multicall_aliases_are_not_identity() {
        assert_eq!(parent(b"42 (cat ) hi\n)) S 322 7 1"), Some(322));
        assert_eq!(parent(b"42 (cat) S -1"), None);
        assert_eq!(parent(b"42 (malformed"), None);
        assert!(applet(b"/usr/sbin/dropbear\0-F"));
        assert!(applet(b"dropbear\0-F"));
        for arg in [
            "dropbearkey\0",
            "/usr/sbin/dropbear-extra\0",
            "busybox\0/usr/sbin/dropbear\0",
            "dropbear",
        ] {
            assert!(!applet(arg.as_bytes()))
        }
        assert_eq!(server_pid("123\n").unwrap(), 123);
        for pid in ["-1", "1", "0", "2\n3", "2147483648", "+4"] {
            assert!(server_pid(pid).is_err())
        }
    }
}
