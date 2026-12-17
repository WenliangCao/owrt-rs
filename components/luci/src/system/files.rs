//! File picker rooted at the upload directory. A chooser does not grant
//! file access: require the actual session's method and path rights. Never
//! hand a caller's path to a generic read/exec or traverse a symlink.
use super::{Call, Json, Request, Response, Session, Status, string, text};
use crate::{bus::object, cgi::edit_lock, session::fresh_token};
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::os::fd::{AsRawFd, OwnedFd};

pub(super) const LABELS: &[&str] = &[
    "Select file…",
    "File not accessible",
    "File",
    "Directory",
    "No entries in this directory",
    "Loading directory contents…",
    "Deselect",
    "Delete",
    "Do you really want to delete \"%s\" ?",
    "Do you really want to delete the \"%s\" directory recursively?",
    "Upload file…",
    "Browse…",
    "Filename",
    "Upload file",
    "Cancel",
    "A directory with the same name already exists.",
    "Overwrite existing file \"%s\" ?",
    "Upload request failed: %s",
    "Delete request failed: %s",
];

const ROOT: &str = "/etc/luci-uploads";
const DIR: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

fn component(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}
fn relative(path: &str) -> Result<&str, Status> {
    let tail = path
        .strip_prefix(ROOT)
        .and_then(|v| v.strip_prefix('/'))
        .ok_or(Status::Bad)?;
    if path.len() >= 4096 || !tail.split('/').all(component) {
        return Err(Status::Bad);
    }
    Ok(tail)
}

fn trusted(fd: OwnedFd) -> Result<OwnedFd, Status> {
    let stat = fs::fstat(&fd).map_err(|_| Status::Unavailable)?;
    if stat.st_uid != 0 || stat.st_mode & 0o022 != 0 {
        return Err(Status::Forbidden);
    }
    Ok(fd)
}
fn directory(path: &str) -> Result<OwnedFd, Status> {
    let mut dir = trusted(fs::open(ROOT, DIR, Mode::empty()).map_err(|_| Status::Unavailable)?)?;
    if path != ROOT {
        for part in relative(path)?.split('/') {
            dir = trusted(fs::openat(dir, part, DIR, Mode::empty()).map_err(|_| Status::Bad)?)?;
        }
    }
    Ok(dir)
}
fn split(path: &str) -> Result<(&str, &str), Status> {
    relative(path)?;
    path.rsplit_once('/').ok_or(Status::Bad)
}
fn kind(dir: &OwnedFd, name: &str) -> Result<FileType, Status> {
    let stat = fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| Status::Bad)?;
    Ok(FileType::from_raw_mode(stat.st_mode))
}
fn regular(dir: &OwnedFd, name: &str) -> Result<(), Status> {
    if kind(dir, name)? != FileType::RegularFile {
        return Err(Status::Bad);
    }
    Ok(())
}

pub(super) fn select(bus: &mut impl Call, s: &Session, path: &str) -> Result<(), Status> {
    let (parent, name) = split(path)?;
    if !s.permits(bus, "file", "list") || !s.has(bus, "file", parent, "list") {
        return Err(Status::Forbidden);
    }
    regular(&directory(parent)?, name)
}

pub(super) fn size(bus: &mut impl Call, s: &Session, path: &str) -> Option<i64> {
    select(bus, s, path).ok()?;
    let stat = s
        .invoke(bus, "file", "stat", [("path", string(path))])
        .ok()?;
    match stat.get("size") {
        Some(Json::Int(n)) if *n >= 0 => Some(*n),
        _ => None,
    }
}

fn listing(bus: &mut impl Call, s: &Session, path: &str) -> Result<Response, Status> {
    if !s.has(bus, "file", path, "list") {
        return Err(Status::Forbidden);
    }
    let _dir = directory(path)?;
    let listing = s
        .invoke(bus, "file", "list", [("path", string(path))])
        .map_err(Status::Ubus)?;
    let entries = listing
        .get("entries")
        .and_then(Json::as_array)
        .ok_or(Status::Unavailable)?;
    let items = entries
        .iter()
        .filter_map(|row| {
            let name = text(row, "name")?;
            let ty = text(row, "type")?;
            if !component(name) || !matches!(ty, "file" | "directory") {
                return None;
            }
            let n = |k| match row.get(k) {
                Some(Json::Int(n)) => Json::Int(*n),
                _ => Json::Int(0),
            };
            Some(object([
                ("name", string(name)),
                ("type", string(ty)),
                ("mtime", n("mtime")),
                ("size", n("size")),
            ]))
        })
        .collect();
    Ok(Response::json(Json::Array(items).to_bytes()))
}

fn remove(bus: &mut impl Call, s: &Session, path: &str) -> Result<Response, Status> {
    let _guard = edit_lock()?;
    let (parent, name) = split(path)?;
    if !s.has(bus, "file", path, "write") || !s.permits(bus, "file", "remove") {
        return Err(Status::Forbidden);
    }
    let dir = directory(parent)?;
    if !matches!(
        kind(&dir, name)?,
        FileType::RegularFile | FileType::Directory
    ) {
        return Err(Status::Bad);
    }
    // rpcd, not this CGI, owns recursive deletion and its ACL checks.
    s.invoke(bus, "file", "remove", [("path", string(path))])
        .map_err(Status::Ubus)?;
    Ok(Response::empty(Status::Ok))
}

// The byte kind and request token have been read by Request. Remaining
// framing: a single absolute UTF-8 picker's path + LF, then the exact blob.
fn header(reader: &mut impl BufRead, len: usize) -> Result<(String, usize), Status> {
    let mut line = String::new();
    let used = reader
        .take(len.min(4096) as u64)
        .read_line(&mut line)
        .map_err(|_| Status::Bad)?;
    if line.pop() != Some('\n') {
        return Err(Status::Bad);
    }
    split(&line)?;
    Ok((line, len - used))
}

fn receive(bus: &mut impl Call, s: &Session, mode: u8, len: usize) -> Result<Response, Status> {
    if !matches!(mode, b'N' | b'R') {
        return Err(Status::Bad);
    }
    let mut reader = BufReader::new(io::stdin().lock());
    let (path, len) = header(&mut reader, len)?;
    let (parent, name) = split(&path)?;
    let authorize = |bus: &mut _| {
        if !s.has(bus, "cgi-io", "upload", "write") || !s.has(bus, "file", &path, "write") {
            return Err(Status::Forbidden);
        }
        Ok(())
    };
    authorize(bus)?;
    let dir = directory(parent)?;
    let stats = fs::fstatvfs(&dir).map_err(|_| Status::Unavailable)?;
    if len as u64 > stats.f_bavail.saturating_mul(stats.f_frsize) {
        return Err(Status::TooLarge);
    }
    let mut file = File::from(
        fs::openat(
            &dir,
            ".",
            OFlags::TMPFILE | OFlags::WRONLY | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| Status::Unavailable)?,
    );
    let copied =
        io::copy(&mut reader.take(len as u64), &mut file).map_err(|_| Status::Unavailable)?;
    if copied != len as u64 {
        return Err(Status::Bad);
    }
    file.sync_data().map_err(|_| Status::Unavailable)?;
    let _guard = edit_lock()?;
    authorize(bus)?;
    let from = format!("/proc/self/fd/{}", file.as_raw_fd());
    if mode == b'N' {
        // Atomic create-if-absent even if another tab added this filename.
        fs::linkat(fs::CWD, from.as_str(), &dir, name, AtFlags::SYMLINK_FOLLOW)
            .map_err(|_| Status::Bad)?;
    } else {
        regular(&dir, name)?;
        let tmp = format!(".luci-{}", fresh_token().map_err(Status::Ubus)?);
        fs::linkat(
            fs::CWD,
            from.as_str(),
            &dir,
            tmp.as_str(),
            AtFlags::SYMLINK_FOLLOW,
        )
        .map_err(|_| Status::Unavailable)?;
        if fs::renameat(&dir, tmp.as_str(), &dir, name).is_err() {
            let _ = fs::unlinkat(&dir, tmp.as_str(), AtFlags::empty());
            return Err(Status::Unavailable);
        }
    }
    Ok(Response::empty(Status::Ok))
}

pub(super) fn action(req: &Request, bus: &mut impl Call, s: &Session) -> Result<Response, Status> {
    if let Some((kind, len)) = req.upload {
        req.action(&s.token, 0)?;
        return receive(bus, s, kind, len);
    }
    req.action(&s.token, 2)?;
    let path = req.posted("path").ok_or(Status::Bad)?;
    match req.posted("file") {
        Some("list") => listing(bus, s, path),
        Some("remove") => remove(bus, s, path),
        _ => Err(Status::Bad),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_visible_components_under_the_exact_root() {
        for name in [
            "",
            "/a",
            "/etc/luci-uploads",
            "/etc/luci-uploads2/test",
            "/etc/luci-uploads/../x",
            "/etc/luci-uploads/x//y",
            "/etc/luci-uploads/.secret",
            "/etc/luci-uploads/path/",
            "/etc/luci-uploads/x\0",
        ] {
            assert!(relative(name).is_err(), "{name}");
        }
        assert_eq!(
            split("/etc/luci-uploads/中文/a b").unwrap(),
            ("/etc/luci-uploads/中文", "a b")
        );
    }
    #[test]
    fn body_is_not_a_text_field_and_cannot_supply_a_missing_terminator() {
        let mut bytes = &b"/etc/luci-uploads/d/test\n\0\xff\n"[..];
        let len = bytes.len();
        assert!(header(&mut bytes, len - 4).is_err());
        let mut bytes = &b"/etc/luci-uploads/d/test\n\0\xff\n"[..];
        assert_eq!(
            header(&mut bytes, len).unwrap(),
            ("/etc/luci-uploads/d/test".to_owned(), 3)
        );
        assert_eq!(bytes, b"\0\xff\n");
    }
}
