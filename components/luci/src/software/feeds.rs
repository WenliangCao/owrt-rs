//! The client may submit new text, not target names. Validate the whole
//! snapshot before beginning a possibly partial multi-file write.
use super::*;
use crate::{bus::object, cgi::edit_lock, staging::hex};
use sha2::{Digest, Sha256};

fn read(bus: &mut impl Call, s: &Session, path: &str) -> Result<String, Status> {
    let info = std::fs::symlink_metadata(path).map_err(|_| Status::Unavailable)?;
    if !info.is_file() {
        return Err(Status::Bad);
    }
    if !s.has(bus, "file", path, "read") {
        return Err(Status::Forbidden);
    }
    let v = s
        .invoke(bus, "file", "read", [("path", string(path))])
        .map_err(Status::Ubus)?;
    v.get("data")
        .and_then(Json::as_str)
        .filter(|text| !text.contains('\0'))
        .map(str::to_owned)
        .ok_or(Status::Unavailable)
}

struct Snapshot {
    revision: String,
    files: Vec<(String, String)>,
}
impl Snapshot {
    fn read(bus: &mut impl Call, s: &Session, m: Manager) -> Result<Self, Status> {
        let dir = if m == Manager::Apk {
            "/etc/apk"
        } else {
            "/etc/opkg"
        };
        let items = s
            .invoke(bus, "file", "list", [("path", string(dir))])
            .map_err(Status::Ubus)?;
        let mut names = match m {
            Manager::Apk => vec![
                "/etc/apk/repositories.d/customfeeds.list".to_owned(),
                "/etc/apk/repositories.d/distfeeds.list".to_owned(),
            ],
            Manager::Opkg => vec!["/etc/opkg.conf".to_owned()],
        };
        for entry in items
            .get("entries")
            .and_then(Json::as_array)
            .ok_or(Status::Unavailable)?
        {
            if entry.get("type").and_then(Json::as_str) != Some("file") {
                continue;
            }
            let name = entry
                .get("name")
                .and_then(Json::as_str)
                .ok_or(Status::Unavailable)?;
            if match m {
                Manager::Apk => name == "repositories",
                Manager::Opkg => name.ends_with(".conf") && !name.contains(['/', '\0']),
            } {
                names.push(format!("{dir}/{name}"));
            }
        }
        if names.len() > 128 {
            return Err(Status::TooLarge);
        }
        names.sort_unstable();
        names.dedup();
        let mut files = Vec::new();
        let mut used = 0;
        let mut hash = Sha256::new();
        for name in names {
            let text = read(bus, s, &name)?;
            used += text.len();
            if used > 100 * 1024 {
                return Err(Status::TooLarge);
            }
            for field in [&name, &text] {
                hash.update(field.as_bytes());
                hash.update([0]);
            }
            files.push((name, text));
        }
        Ok(Self {
            revision: hex(&hash.finalize()),
            files,
        })
    }
}
pub(super) fn load(bus: &mut impl Call, s: &Session, m: Manager) -> Result<Response, Status> {
    let snapshot = Snapshot::read(bus, s, m)?;
    let files = snapshot
        .files
        .into_iter()
        .map(|(path, text)| Json::Array(vec![string(path), string(text)]))
        .collect();
    Ok(Response::json(
        object([
            ("version", string(snapshot.revision)),
            ("files", Json::Array(files)),
        ])
        .to_bytes(),
    ))
}
pub(super) fn save(
    bus: &mut impl Call,
    s: &Session,
    m: Manager,
    version: &str,
    changes: &[Json],
) -> Result<Response, Status> {
    let _guard = edit_lock()?;
    let current = Snapshot::read(bus, s, m)?;
    if version != current.revision || changes.len() != current.files.len() {
        return Err(Status::Bad);
    }
    let mut edits = Vec::new();
    for ((path, original), v) in current.files.iter().zip(changes) {
        let text = v
            .as_str()
            .filter(|t| !t.contains('\0'))
            .ok_or(Status::Bad)?;
        if original == text {
            continue;
        }
        if !s.has(bus, "file", path, "write") {
            return Err(Status::Forbidden);
        }
        edits.push((path, text));
    }
    for (path, text) in edits {
        s.invoke(
            bus,
            "file",
            "write",
            [("path", string(path)), ("data", string(text))],
        )
        .map_err(Status::Ubus)?;
        if read(bus, s, path)? != text {
            return Err(Status::Unavailable);
        }
    }
    Ok(Response::json(b"true".to_vec()))
}
