//! Generated HTTP authentication never enters service argv or the bus.
use super::{get, list};
use owrt_uci::Section;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Error, ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

fn directory(path: &str) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let d = fs::symlink_metadata(path)?;
    if !d.is_dir() || d.uid() != 0 || d.mode() & 0o022 != 0 {
        return Err(Error::other("untrusted uhttpd state directory"));
    }
    Ok(())
}

fn credentials<'a>(
    s: &'a Section,
    sections: &'a [Section],
) -> impl Iterator<Item = [&'a str; 3]> {
    list(s, "httpauth")
        .filter_map(|name| sections.iter().find(|row| row.name == name))
        .map(|row| ["prefix", "username", "password"].map(|key| get(Some(row), key, "")))
        .filter(|fields| fields.iter().all(|v| !v.is_empty()))
}

fn publish(
    mut tmp: File,
    dest: &Path,
    source: &Path,
    s: &Section,
    sections: &[Section],
) -> io::Result<()> {
    for [prefix, username, password] in credentials(s, sections) {
        if [prefix, username, password]
            .iter()
            .any(|v| v.contains(['\r', '\n']))
        {
            return Err(Error::other("invalid multi-line HTTP authentication field"));
        }
        writeln!(tmp, "{prefix}:{username}:{password}")?;
    }
    match File::open("/etc/httpd.conf") {
        Ok(mut f) => {
            io::copy(&mut f, &mut tmp)?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    tmp.sync_all()?;
    fs::rename(source, dest)
}

pub(super) fn auth(s: &Section, sections: &[Section]) -> io::Result<Option<String>> {
    if !get(Some(s), "config", "").is_empty() {
        return Ok(None);
    }
    if !s
        .name
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return Err(Error::other("invalid uhttpd instance name"));
    }
    directory("/var/etc")?;
    directory("/var/etc/uhttpd")?;
    let path = format!("/var/etc/uhttpd/httpd.{}.conf", s.name);
    if credentials(s, sections).next().is_none() {
        match fs::remove_file(&path) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => return Ok(None),
        }
    }
    let source = format!("{path}.{}", std::process::id());
    let tmp = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&source)?;
    if let Err(e) = publish(tmp, Path::new(&path), Path::new(&source), s, sections) {
        let _ = fs::remove_file(source);
        return Err(e);
    }
    Ok(Some(path))
}
