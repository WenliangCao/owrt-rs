//! TEST COPY ONLY. No kernel module calls or live paths in this adapter.
use super::Log;
use std::ffi::{CStr, OsString};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) const PROC: &str = "proc/modules";
pub(super) const CONFIG: &str = "etc/modules.conf";
pub(super) const DEFAULT: &[u8] = b"etc/modules.d/";

pub(super) fn release() -> OsString {
    OsString::from("6.12.112")
}

pub(super) fn roots() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(paths) = std::env::var_os("FIXTURE_ROOTS") {
        dirs.extend(std::env::split_paths(&paths));
    }
    dirs.push(PathBuf::from("lib"));
    dirs
}

fn result() -> io::Result<()> {
    static STEP: AtomicUsize = AtomicUsize::new(0);
    let at = STEP.fetch_add(1, Ordering::Relaxed);
    let code = std::env::var("RESULTS").unwrap_or_default();
    match code.as_bytes().get(at) {
        Some(b'e') => Err(io::Error::from_raw_os_error(17)),
        Some(b'i') => Err(io::Error::from_raw_os_error(4)),
        Some(b'p') => Err(io::Error::from_raw_os_error(1)),
        Some(b'f') => Err(io::Error::from_raw_os_error(5)),
        _ => Ok(()),
    }
}

pub(super) fn insert(image: &[u8], opts: &CStr) -> io::Result<()> {
    if std::env::var_os("MEASURE").is_none() {
        let mut out = io::stdout().lock();
        write!(out, "I{}:", image.len())?;
        out.write_all(image)?;
        out.write_all(opts.to_bytes_with_nul())?;
        out.flush()?;
    }
    result()
}

pub(super) fn remove(name: &CStr) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(b"R0:")?;
    out.write_all(name.to_bytes_with_nul())?;
    out.flush()?;
    result()
}

pub(super) fn emit(log: &Log, priority: u8, message: &[u8]) {
    let _ = log.applet;
    let mut err = io::stderr().lock();
    let _ = write!(err, "{priority}:");
    let _ = err.write_all(message);
}
