//! fstab edits belong to a session. The three buttons operating on the
//! running system have a separate, closed command set and never apply a journal.
mod render;
mod stage;
#[cfg(test)]
mod tests;

use super::{input, members, package, rows::Rows, text};
use crate::{
    bus::{Call, string},
    cgi::{Request, Response, Status},
    page::Page,
    session::Session,
};
use owrt_ubus::{json::Json, status};
use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};

pub const PATH: &str = "admin/system/mounts";
const CONFIG: &str = "fstab";
const FLAGS: [(&str, bool, &str, &str); 5] = [
    (
        "anon_swap",
        false,
        "Anonymous Swap",
        "Mount swap not specifically configured",
    ),
    (
        "anon_mount",
        false,
        "Anonymous Mount",
        "Mount filesystems not specifically configured",
    ),
    (
        "auto_swap",
        true,
        "Automount Swap",
        "Automatically mount swap on hotplug",
    ),
    (
        "auto_mount",
        true,
        "Automount Filesystem",
        "Automatically mount filesystems on hotplug",
    ),
    (
        "check_fs",
        false,
        "Check filesystems before mount",
        "Automatically check filesystem for errors before mounting",
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Mount,
    Swap,
}
impl Kind {
    fn parse(kind: &str) -> Result<Self, Status> {
        match kind {
            "mount" => Ok(Self::Mount),
            "swap" => Ok(Self::Swap),
            _ => Err(Status::Bad),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Mount => "mount",
            Self::Swap => "swap",
        }
    }
    fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Mount => &[
                "enabled", "uuid", "label", "device", "target", "fstype", "options",
            ],
            Self::Swap => &["enabled", "uuid", "label", "device"],
        }
    }
}

struct Config {
    rows: Rows,
    revision: String,
}
impl Config {
    fn read(bus: &mut impl Call, s: &Session) -> Result<Self, Status> {
        let data = match package(bus, s, CONFIG) {
            Ok(v) => v,
            Err(Status::Ubus(status::NOT_FOUND)) => Json::Object(Vec::new()),
            Err(e) => return Err(e),
        };
        Self::new(data)
    }

    fn new(data: Json) -> Result<Self, Status> {
        // Include vendor options in stale detection for whole-file replacement,
        // without copying them into HTML. This is not an authorization token.
        let mut hash = DefaultHasher::new();
        data.to_bytes().hash(&mut hash);
        let revision = format!("{:016x}", hash.finish());
        let rows = Rows::new(data)?;
        for (_, row) in rows.iter() {
            let scalar = |k: &str| row.get(k).is_none_or(|v| v.as_str().is_some());
            match text(row, ".type") {
                Some("global") if FLAGS.iter().any(|(k, ..)| !scalar(k)) => {
                    return Err(Status::Unavailable);
                }
                Some(kind)
                    if Kind::parse(kind).is_ok_and(|k| k.fields().iter().any(|f| !scalar(f))) =>
                {
                    return Err(Status::Unavailable);
                }
                _ => {}
            }
        }
        Ok(Self { rows, revision })
    }
    fn of(&self, kind: &'static str) -> impl Iterator<Item = (&str, &Json)> {
        self.rows
            .iter()
            .filter(move |(_, r)| text(r, ".type") == Some(kind))
    }
    fn globals(&self) -> impl Iterator<Item = (&str, &Json)> {
        let empty = self.of("global").next().is_none();
        self.of("global").chain(empty.then_some(("", &Json::Null)))
    }
    fn editor(&self, id: &str) -> Result<(&str, Kind, &Json), Status> {
        let (id, row) = self.rows.find(id)?;
        Ok((
            id,
            Kind::parse(text(row, ".type").ok_or(Status::Bad)?)?,
            row,
        ))
    }
    fn editable(&self) -> impl Iterator<Item = (&str, &Json)> {
        self.of("mount").chain(self.of("swap"))
    }
    fn values(&self) -> Json {
        Json::Object(
            self.editable()
                .map(|(id, row)| {
                    let fields = if text(row, ".type") == Some("mount") {
                        Kind::Mount
                    } else {
                        Kind::Swap
                    }
                    .fields();
                    (
                        id.to_owned(),
                        Json::Object(
                            fields
                                .iter()
                                .filter_map(|&key| {
                                    row.get(key).map(|value| (key.to_owned(), value.clone()))
                                })
                                .collect(),
                        ),
                    )
                })
                .collect(),
        )
    }
}

fn filesystems(bus: &mut impl Call, s: &Session) -> Result<BTreeSet<String>, Status> {
    let mut list = BTreeSet::new();
    for path in ["/proc/filesystems", "/etc/filesystems"] {
        let reply = match s.invoke(bus, "file", "read", [("path", string(path))]) {
            Ok(v) => v,
            Err(status::NOT_FOUND) => continue,
            Err(code) => return Err(Status::Ubus(code)),
        };
        for line in text(&reply, "data").ok_or(Status::Unavailable)?.lines() {
            if path == "/proc/filesystems" && line.starts_with("nodev\t") {
                continue;
            }
            if !line.trim().is_empty() {
                list.insert(line.trim().to_owned());
            }
        }
    }
    Ok(list)
}

fn mounted(bus: &mut impl Call, s: &Session) -> Result<Vec<Json>, Status> {
    let reply = s
        .invoke(bus, "luci", "getMountPoints", [])
        .map_err(Status::Ubus)?;
    let Some(Json::Array(items)) = reply.get("result") else {
        return Err(Status::Unavailable);
    };
    Ok(items.clone())
}

fn safe_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.chars().any(char::is_control)
        && (path == "/" || path[1..].split('/').all(|p| !matches!(p, "" | "." | "..")))
}

fn offered(path: &str) -> bool {
    safe_path(path)
        && !matches!(path, "/" | "/overlay" | "/rom" | "/tmp" | "/dev")
        && !path.starts_with("/tmp/")
        && !path.starts_with("/dev/")
}

fn resolve<'a>(live: &'a [Json], device: &str, requested: &str) -> Result<&'a str, Status> {
    // Never pass a posted path through. Resolve a unique, current row and reject
    // stale devices, stacked mounts, aliases, and special trees.
    if !offered(requested)
        || matches!(
            requested.split('/').nth(1),
            Some("sys" | "proc" | "rom" | "overlay")
        )
    {
        return Err(Status::Bad);
    }
    let mut matches = live
        .iter()
        .filter(|row| text(row, "mount") == Some(requested));
    let row = matches.next().ok_or(Status::Bad)?;
    if matches.next().is_some() || text(row, "device") != Some(device) {
        return Err(Status::Bad);
    }
    text(row, "mount").ok_or(Status::Bad)
}

pub fn view(
    page: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<String, Status> {
    let config = Config::read(bus, s)?;
    let devices = s
        .invoke(bus, "luci", "getBlockDevices", [])
        .map_err(Status::Ubus)?;
    let live = mounted(bus, s)?;
    let filesystems = filesystems(bus, s)?;
    let writable = writable && s.has(bus, "uci", CONFIG, "write");
    Ok(render::render(
        page,
        &config,
        &devices,
        &live,
        &filesystems,
        &s.token,
        writable,
    ))
}

pub enum Outcome {
    Journal,
    Immediate(Response),
}

fn execute(
    bus: &mut impl Call,
    s: &Session,
    program: &'static str,
    arg: &str,
) -> Result<i64, Status> {
    if !s.has(bus, "file", program, "exec") {
        return Err(Status::Forbidden);
    }
    let reply = s
        .invoke(
            bus,
            "file",
            "exec",
            [
                ("command", string(program)),
                ("params", Json::Array(vec![string(arg)])),
            ],
        )
        .map_err(Status::Ubus)?;
    match reply.get("code") {
        Some(Json::Int(code)) => Ok(*code),
        _ => Err(Status::Unavailable),
    }
}

fn detect(bus: &mut impl Call, s: &Session) -> Result<(), Status> {
    // Detection replaces on-disk configuration. Never silently discard or
    // reinterpret the same session's pending fstab operations.
    let data = s.invoke(bus, "uci", "changes", []).map_err(Status::Ubus)?;
    let Some(changes @ Json::Object(_)) = data.get("changes") else {
        return Err(Status::Unavailable);
    };
    if let Some(delta) = changes.get(CONFIG)
        && !delta.as_array().is_some_and(|a| a.is_empty())
    {
        return Err(Status::Bad);
    }
    let reply = s
        .invoke(bus, "luci", "setBlockDetect", [])
        .map_err(Status::Ubus)?;
    if reply.get("result") != Some(&Json::Bool(true)) {
        return Err(Status::Unavailable);
    }
    Ok(())
}

pub fn submit(
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Outcome, Status> {
    req.action(&s.token, 2)?;
    if !writable || !s.has(bus, "uci", CONFIG, "write") {
        return Err(Status::Forbidden);
    }
    let action = input(req, "command")?;
    let _guard = crate::cgi::edit_lock()?;
    let config = Config::read(bus, s)?;
    if req.posted("before") != Some(&config.revision) {
        return Err(Status::Bad);
    }
    let code = match action.as_array().ok_or(Status::Bad)? {
        [Json::Str(op)] if op == "detect" => {
            detect(bus, s)?;
            0
        }
        [Json::Str(op)] if op == "mount" => execute(bus, s, "/sbin/block", "mount")?,
        [Json::Str(op), Json::Str(device), Json::Str(path)] if op == "unmount" => {
            let live = mounted(bus, s)?;
            execute(bus, s, "/bin/umount", resolve(&live, device, path)?)?
        }
        [Json::Str(op), globals, enabled, moves, edit] if op == "save" => {
            let plan = config.plan(globals, enabled, moves, edit, || filesystems(bus, s))?;
            plan.stage(bus, s)?;
            return Ok(Outcome::Journal);
        }
        _ => return Err(Status::Bad),
    };
    Ok(Outcome::Immediate(Response::json(
        Json::Int(code).to_bytes(),
    )))
}
