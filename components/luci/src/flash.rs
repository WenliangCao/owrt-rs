//! Backup and image preparation have three different lifetimes: the
//! directly edited pattern file, streaming responses and a pending upload.
mod layout;
mod render;
mod upload;

use crate::{
    bus::{Call, object, string},
    cgi::{Request, Response, Status, edit_lock},
    direct,
    page::Page,
    session::Session,
};
use layout::Layout;
use owrt_ubus::{
    json::{Json, parse_unique},
    status,
};
use sha2::{Digest, Sha256};
use upload::{Artifact, Options};

pub const PATH: &str = "admin/system/flash";
const CONF: &str = "/etc/sysupgrade.conf";
const UPGRADE: &str = "/sbin/sysupgrade";

fn read(bus: &mut impl Call, s: &Session, path: &str) -> Result<String, Status> {
    let v = match s.invoke(bus, "file", "read", [("path", string(path))]) {
        Ok(v) => v,
        Err(status::NOT_FOUND) => return Ok(String::new()),
        Err(code) => return Err(Status::Ubus(code)),
    };
    v.get("data")
        .and_then(Json::as_str)
        .filter(|x| !x.contains('\0'))
        .map(str::to_owned)
        .ok_or(Status::Unavailable)
}

struct Output {
    code: i64,
    stdout: String,
    stderr: String,
}
fn exec(
    bus: &mut impl Call,
    s: &Session,
    program: &'static str,
    args: &[&'static str],
) -> Result<Output, Status> {
    // Some firmware ACLs grant the command with its entire argv rather
    // than permission to run an executable with arbitrary parameters.
    if !s.has(bus, "file", program, "exec")
        && (args.is_empty()
            || !s.has(
                bus,
                "file",
                &format!("{program} {}", args.join(" ")),
                "exec",
            ))
    {
        return Err(Status::Forbidden);
    }
    let v = s
        .invoke(
            bus,
            "file",
            "exec",
            [
                ("command", string(program)),
                (
                    "params",
                    Json::Array(args.iter().map(|x| string(*x)).collect()),
                ),
            ],
        )
        .map_err(Status::Ubus)?;
    let Some(Json::Int(code)) = v.get("code") else {
        return Err(Status::Unavailable);
    };
    let output = |key| match v.get(key) {
        Some(Json::Str(x)) => Ok(x.clone()),
        None => Ok(String::new()),
        _ => Err(Status::Unavailable),
    };
    Ok(Output {
        code: *code,
        stdout: output("stdout")?,
        stderr: output("stderr")?,
    })
}

fn json(value: Json) -> Response {
    Response::json(value.to_bytes())
}
fn result(state: &str) -> Response {
    json(object([("state", string(state))]))
}
fn failure(page: &Page, reason: &str, output: &Output) -> Response {
    let message = page.lang.tr(reason).replace("%d", &output.code.to_string());
    json(object([
        ("state", string("error")),
        ("message", string(message)),
        ("detail", string(&output.stderr)),
    ]))
}
fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}
fn revision(raw: &str) -> String {
    hex(&Sha256::digest(raw.as_bytes()))
}

fn save(bus: &mut impl Call, s: &Session, before: &str, input: &str) -> Result<Response, Status> {
    let text = crate::services::normalize(input)?;
    if !s.has(bus, "file", CONF, "write") {
        return Err(Status::Forbidden);
    }
    let _guard = edit_lock()?;
    if revision(&read(bus, s, CONF)?) != before {
        return Err(Status::Bad);
    }
    s.invoke(
        bus,
        "file",
        "write",
        [("path", string(CONF)), ("data", string(&text))],
    )
    .map_err(Status::Ubus)?;
    if read(bus, s, CONF)? != text {
        return Err(Status::Unavailable);
    }
    Ok(json(object([
        ("state", string("saved")),
        ("revision", string(revision(&text))),
    ])))
}

pub fn view(
    page: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<String, Status> {
    let layout = Layout::read(bus, s)?;
    let text = read(bus, s, CONF)?;
    Ok(render::view(page, &layout, &text, &s.token, writable))
}

fn authorized(bus: &mut impl Call, s: &Session, op: &str) -> Result<(), Status> {
    if s.has(
        bus,
        "cgi-io",
        op,
        if op == "upload" { "write" } else { "read" },
    ) {
        Ok(())
    } else {
        Err(Status::Forbidden)
    }
}

// A browser-fetched image shares the normal staging and one-use review
// ticket. Only its 64-byte ASCII SHA-256 prefix is additional.
fn expected_digest(
    input: &mut impl std::io::Read,
    len: usize,
) -> Result<([u8; 64], usize), Status> {
    let mut hash = [0u8; 64];
    if len <= hash.len()
        || input.read_exact(&mut hash).is_err()
        || !hash.iter().all(u8::is_ascii_hexdigit)
    {
        return Err(Status::Bad);
    }
    Ok((hash, len - hash.len()))
}

#[test]
fn checksum_prefix_is_exact_and_does_not_swallow_image_bytes() {
    let data = format!("{}abc", "Af".repeat(32));
    let mut input = data.as_bytes();
    let (_, n) = expected_digest(&mut input, data.len()).unwrap();
    assert_eq!(n, 3);
    assert_eq!(input, b"abc");
    for s in ["a".repeat(64), "g".repeat(65), "a".repeat(63)] {
        assert!(expected_digest(&mut s.as_bytes(), s.len()).is_err());
    }
    assert!(expected_digest(&mut &b"tiny"[..], 75).is_err());
}

pub fn submit(
    page: &Page,
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Response, Status> {
    if !writable {
        return Err(Status::Forbidden);
    }
    if let Some((kind, len)) = req.upload {
        req.action(&s.token, 0)?;
        let kind = match kind {
            b'B' => Artifact::Backup,
            b'F' => Artifact::Image,
            b'A' => {
                let (hash, n) = expected_digest(&mut std::io::stdin().lock(), len)?;
                return Artifact::Image.receive(page, bus, s, n, Some(hash));
            }
            _ => return Err(Status::Bad),
        };
        return kind.receive(page, bus, s, len, None);
    }
    let data =
        parse_unique(req.submission(&s.token, "command")?.as_bytes()).map_err(|_| Status::Bad)?;
    let [Json::Str(op), args @ ..] = data.as_array().ok_or(Status::Bad)? else {
        return Err(Status::Bad);
    };
    match (op.as_str(), args) {
        ("backup", []) => {
            authorized(bus, s, "backup")?;
            direct::backup(s)
        }
        ("block", [Json::Str(id)]) => {
            authorized(bus, s, "download")?;
            let n = id.parse::<u32>().map_err(|_| Status::Bad)?;
            if *id != n.to_string() {
                return Err(Status::Bad);
            }
            let layout = Layout::read(bus, s)?;
            let host = read(bus, s, "/proc/sys/kernel/hostname")?;
            let name = layout.filename(n, &host)?;
            if !s.has(bus, "file", &format!("/dev/mtdblock{n}"), "read") {
                return Err(Status::Forbidden);
            }
            direct::block(s, n, &name)
        }
        ("list", []) => {
            let v = exec(bus, s, UPGRADE, &["--list-backup"])?;
            if v.code != 0 {
                return Ok(failure(
                    page,
                    "The sysupgrade command failed with code %d",
                    &v,
                ));
            }
            Ok(json(object([
                ("state", string("list")),
                ("html", string(render::list(page, &v.stdout))),
            ])))
        }
        ("save", [Json::Str(tag), Json::Str(text)]) => save(bus, s, tag, text),
        ("reset", []) => {
            let _guard = edit_lock()?;
            if !Layout::read(bus, s)?.reset {
                return Err(Status::Bad);
            }
            let v = exec(bus, s, "/sbin/firstboot", &["-r", "-y"])?;
            if v.code != 0 {
                return Ok(failure(page, "The reset command failed with code %d", &v));
            }
            Ok(result("reset"))
        }
        ("cancel", [Json::Str(kind), Json::Str(key)]) => {
            let kind = match kind.as_str() {
                "backup" => Artifact::Backup,
                "image" => Artifact::Image,
                _ => return Err(Status::Bad),
            };
            kind.finish(page, bus, s, key, None)
        }
        ("restore", [Json::Str(key)]) => {
            Artifact::Backup.finish(page, bus, s, key, Some(Options::Restore))
        }
        (
            "flash",
            [
                Json::Str(key),
                Json::Bool(keep),
                Json::Bool(force),
                Json::Bool(skip),
                Json::Bool(pkgs),
            ],
        ) => Artifact::Image.finish(
            page,
            bus,
            s,
            key,
            Some(Options::Flash {
                keep: *keep,
                force: *force,
                skip: *skip,
                pkgs: *pkgs,
            }),
        ),
        _ => Err(Status::Bad),
    }
}
