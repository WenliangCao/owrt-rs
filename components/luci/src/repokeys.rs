//! The selected package manager owns its own trust directory. Neither a
//! posted path nor a failed permission check selects a write destination.
mod render;
use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status, edit_lock},
    keyfile,
    page::Page,
    session::Session,
};
use owrt_ubus::{json::Json, status};

const MAX_FILES: usize = 256;
const MAX_BYTES: usize = 256 * 1024;

pub const PATH: &str = "admin/system/admin/repokeys";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Store {
    Apk,
    Opkg,
}

impl Store {
    fn dir(self) -> &'static str {
        match self {
            Self::Apk => "/etc/apk/keys/",
            Self::Opkg => "/etc/opkg/keys/",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Apk => "apk",
            Self::Opkg => "opkg",
        }
    }
    fn detect(bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        match s.invoke(bus, "file", "stat", [("path", string(Self::Apk.dir()))]) {
            Ok(d) if d.get("type").and_then(Json::as_str) == Some("directory") => Ok(Self::Apk),
            Err(status::NOT_FOUND) => Ok(Self::Opkg),
            Err(e) => Err(Status::Ubus(e)),
            Ok(_) => Err(Status::Unavailable),
        }
    }
    fn visible(bus: &mut impl Call, s: &Session, writable: bool) -> Result<Self, Status> {
        // A limited LuCI login can have list/read but no ubus file.stat.
        // Both reference roots fall back to opkg in this read-only case.
        match Self::detect(bus, s) {
            Err(Status::Ubus(status::PERMISSION_DENIED)) if !writable => Ok(Self::Opkg),
            result => result,
        }
    }
    fn new_name(self, upload: &str) -> Result<String, Status> {
        if !leaf(upload) {
            return Err(Status::Bad);
        }
        let stem = upload.split('.').next().ok_or(Status::Bad)?;
        let name = match self {
            Self::Apk => format!("{stem}.pem"),
            Self::Opkg => stem.to_owned(),
        };
        if !leaf(&name) || reserved(&name) {
            return Err(Status::Bad);
        }
        Ok(name)
    }
    fn keys(self, bus: &mut impl Call, s: &Session) -> Result<Vec<Key>, Status> {
        let list = s
            .invoke(bus, "file", "list", [("path", string(self.dir()))])
            .map_err(Status::Ubus)?;
        let mut keys = Vec::new();
        let mut total = 0;
        for item in list
            .get("entries")
            .and_then(Json::as_array)
            .ok_or(Status::Unavailable)?
        {
            // Do not follow a link, turn an unreadable file into a free
            // name, or let the recursive remove RPC target a directory.
            let name = item
                .get("name")
                .and_then(Json::as_str)
                .filter(|n| leaf(n))
                .ok_or(Status::Unavailable)?;
            if item.get("type").and_then(Json::as_str) != Some("file") {
                return Err(Status::Unavailable);
            }
            let path = format!("{}{name}", self.dir());
            let data = keyfile::read(bus, s, &path)?.ok_or(Status::Unavailable)?;
            total += data.len();
            if total > MAX_BYTES || keys.len() >= MAX_FILES {
                return Err(Status::TooLarge);
            }
            let content = String::from_utf8(data).map_err(|_| Status::Unavailable)?;
            if content.contains('\0') {
                return Err(Status::Unavailable);
            }
            keys.push(Key {
                name: name.to_owned(),
                content,
            });
        }
        Ok(keys)
    }
}

struct Key {
    name: String,
    content: String,
}

fn leaf(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}

// The original compares a lower-cased result to the unmodified name.
// In particular mixed-case files remain protected, not just release keys.
fn reserved(name: &str) -> bool {
    if name == "d310c6f2833e97f7"
        || name.starts_with("openwrt-snapshots")
        || name.to_lowercase() != name
    {
        return true;
    }
    name.strip_prefix("openwrt-")
        .and_then(|n| n.split_once('.'))
        .is_some_and(|(major, minor)| {
            !major.is_empty()
                && major.bytes().all(|b| b.is_ascii_digit())
                && minor.as_bytes().first().is_some_and(u8::is_ascii_digit)
        })
}

fn whitespace(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

fn same_key(a: &str, b: &str) -> bool {
    a.split(whitespace)
        .filter(|w| !w.is_empty())
        .eq(b.split(whitespace).filter(|w| !w.is_empty()))
}

// LuCI only identifies the public PEM envelope. Actual trust/signature
// validation remains the package manager's job.
fn pem(text: &str) -> bool {
    text.split("-BEGIN ").skip(1).any(|part| {
        part.split_once("PUBLIC KEY-").is_some_and(|(kind, _)| {
            kind.is_empty()
                || (kind.len() >= 2
                    && kind.ends_with(' ')
                    && kind.bytes().all(|b| b == b' ' || b.is_ascii_uppercase()))
        })
    })
}

pub fn view(
    page: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<String, Status> {
    let store = Store::visible(bus, s, writable)?;
    let keys = store.keys(bus, s)?;
    Ok(render::view(page, &s.token, store, &keys, writable))
}

enum Edit<'a> {
    Add { upload: &'a str, data: &'a str },
    Remove { name: &'a str, seen: &'a str },
}

impl Edit<'_> {
    fn apply(self, store: Store, bus: &mut impl Call, s: &Session) -> Result<Response, Status> {
        let keys = store.keys(bus, s)?;
        match self {
            Self::Add { upload, data } => {
                if data.trim_matches(whitespace).is_empty()
                    || data.contains("PRIVATE KEY-")
                    || pem(data) != (store == Store::Apk)
                {
                    return Ok(Response::empty(Status::Bad).body("invalid"));
                }
                if keys.iter().any(|k| same_key(&k.content, data)) {
                    return Ok(Response::empty(Status::Bad).body("duplicate"));
                }
                if keys.len() >= MAX_FILES
                    || data.len() + keys.iter().map(|k| k.content.len()).sum::<usize>() > MAX_BYTES
                {
                    return Err(Status::TooLarge);
                }
                let name = store.new_name(upload)?;
                // Never silently overwrite a different key under the same
                // prefix, including on same-millisecond submissions.
                if keys.iter().any(|k| k.name == name) {
                    return Err(Status::Bad);
                }
                let path = format!("{}{name}", store.dir());
                keyfile::write(bus, s, &path, data.as_bytes())?;
            }
            Self::Remove { name, seen } => {
                // Select the actual listed file, not a client path. A
                // confirmation cannot delete a replacement with new bytes.
                let key = keys
                    .iter()
                    .find(|k| k.name == name && k.content == seen)
                    .ok_or(Status::Bad)?;
                if reserved(&key.name) {
                    return Err(Status::Forbidden);
                }
                let path = format!("{}{}", store.dir(), key.name);
                s.invoke(bus, "file", "remove", [("path", string(path))])
                    .map_err(Status::Ubus)?;
                if store.keys(bus, s)?.iter().any(|k| k.name == name) {
                    return Err(Status::Unavailable);
                }
            }
        }
        Ok(Response::empty(Status::Ok))
    }
}

pub fn submit(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Response, Status> {
    if !writable {
        return Err(Status::Forbidden);
    }
    req.action(&s.token, 3)?;
    let name = req.posted("name").ok_or(Status::Bad)?;
    let shown = req.posted("store").ok_or(Status::Bad)?;
    let edit = match (req.posted("add"), req.posted("remove")) {
        (Some(data), None) => Edit::Add { upload: name, data },
        (None, Some(seen)) => Edit::Remove { name, seen },
        _ => return Err(Status::Bad),
    };
    let _lock = edit_lock()?;
    let store = Store::detect(bus, s)?;
    if shown != store.name() {
        return Err(Status::Bad);
    }
    edit.apply(store, bus, s)
}

#[cfg(test)]
mod tests;
