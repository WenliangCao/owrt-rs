//! All external effects not covered by the plain file reader. Kernel calls
//! use rustix with no force, signature override or version-ignore flags.
use super::{Applet, Log};
use std::ffi::{CStr, CString, OsString};
use std::io::{self, IsTerminal, Write};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

pub(super) const PROC: &str = "/proc/modules";
pub(super) const CONFIG: &str = "/etc/modules.conf";
pub(super) const DEFAULT: &[u8] = b"/etc/modules.d/";

pub(super) fn release() -> OsString {
    OsString::from_vec(rustix::system::uname().release().to_bytes().to_vec())
}

pub(super) fn roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(paths) = std::env::var_os("LD_LIBRARY_PATH") {
        roots.extend(std::env::split_paths(&paths).map(|p| {
            if p.as_os_str().is_empty() {
                PathBuf::from("/")
            } else {
                p
            }
        }));
    }
    roots.push(PathBuf::from("/lib"));
    roots
}

pub(super) fn insert(image: &[u8], opts: &CStr) -> io::Result<()> {
    rustix::system::init_module(image, opts).map_err(Into::into)
}

pub(super) fn remove(name: &CStr) -> io::Result<()> {
    rustix::system::delete_module(name, 0).map_err(Into::into)
}

pub(super) fn emit(log: &Log, priority: u8, message: &[u8]) {
    if log.applet == Applet::Loader || std::env::var_os("PREINIT").as_deref() == Some("1".as_ref())
    {
        // ulog uses a single kmsg record, priority only (no facility).
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/kmsg")
        {
            let mut line = Vec::with_capacity(message.len() + 16);
            line.extend_from_slice(&[b'<', b'0' + priority, b'>']);
            line.extend_from_slice(log.applet.ident().to_bytes());
            line.extend_from_slice(b": ");
            line.extend_from_slice(message);
            let _ = f.write_all(&line);
        }
    } else if io::stdout().is_terminal() {
        let _ = io::stderr().write_all(message);
    } else if let Ok(line) = CString::new(message) {
        use owrt_platform::procd::compatibility::{open_daemon_log, syslog_line};
        open_daemon_log(log.applet.ident());
        syslog_line(priority.into(), &line);
    }
}
