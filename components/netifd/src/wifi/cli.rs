//! /sbin/wifi as an opt-in netifd applet. It remains a separate caller:
//! unlike a daemon callback it can safely wait for network.reload.
use super::{detect, model::members, schema, Result};
use owrt_ubus::{blob::BlobBuf, conn, convert, json::Json, status, Connection};
use std::io::{self, IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

const SCRIPT: &str = "/sbin/wifi";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Op {
    Down,
    Reload,
    Up,
    Reconf,
    Status,
}
impl Op {
    fn target(self) -> (&'static str, &'static str) {
        let key = match self {
            Self::Reload => return ("network", "reload"),
            Self::Down => "down",
            Self::Reconf => "reconf",
            Self::Up => "up",
            Self::Status => "status",
        };
        ("network.wireless", key)
    }
}

fn sequence(command: &str) -> Option<&'static [Op]> {
    use Op::*;
    Some(match command {
        "" | "up" => &[Down, Reload, Up],
        "down" => &[Down],
        "reconf" => &[Reload, Reconf],
        "reload" => &[Reload],
        "status" | "isup" => &[Status],
        _ => return None,
    })
}

fn legacy() -> i32 {
    let _ = Command::new("/bin/sh")
        .arg(SCRIPT)
        .args(std::env::args_os().skip(3))
        .exec();
    127
}

fn has_hooks(dir: &Path) -> bool {
    std::fs::read_dir(dir).map_or(true, |mut entries| {
        entries.any(|entry| {
            entry.is_err() || entry.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "sh"))
        })
    })
}

/// Indent already encoded JSON like blobmsg_format_json_indent(…, 0),
/// including a separator just inside each empty container.
fn pretty(bytes: &[u8], out: &mut impl Write) -> Result<()> {
    let mut level = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let indent = |out: &mut dyn Write, depth: usize| {
        out.write_all(&b"\n\t\t\t\t\t\t\t\t\t\t\t\t\t\t\t\t"[..1 + depth.min(16)])
    };
    let mut start = 0;
    for (i, &byte) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' && in_string {
            escaped = true;
            continue;
        }
        if byte == b'"' {
            in_string = !in_string;
            continue;
        }
        if in_string {
            continue;
        }
        match byte {
            b'{' | b'[' | b',' => {
                out.write_all(&bytes[start..=i])?;
                if byte != b',' {
                    level += 1;
                }
                indent(out, level)?;
                start = i + 1;
            }
            b'}' | b']' => {
                out.write_all(&bytes[start..i])?;
                level = level.saturating_sub(1);
                indent(out, level)?;
                start = i;
            }
            b':' => {
                out.write_all(&bytes[start..=i])?;
                out.write_all(b" ")?;
                start = i + 1;
            }
            _ => {}
        }
    }
    out.write_all(&bytes[start..])?;
    out.write_all(b"\n")
}

fn request(op: Op, selector: &str) -> BlobBuf {
    let mut args = BlobBuf::new();
    if op != Op::Reload && !selector.is_empty() {
        args.msg_string("device", selector);
    }
    args
}

fn status_code(v: &Json) -> i32 {
    i32::from(
        members(Some(v))
            .iter()
            .any(|(_, v)| matches!(v.get("up"), Some(Json::Bool(false) | Json::Int(0)))),
    )
}

fn invoke(op: Op, selector: &str, isup: bool) -> i32 {
    let (path, method) = op.target();
    let args = request(op, selector);
    let Ok(mut bus) = Connection::connect(None) else {
        eprintln!("Failed to connect to ubus");
        return if isup { 0 } else { 255 };
    };
    let id = match bus.lookup_id(path, 30_000) {
        Ok(id) => id,
        Err(e) => {
            let code = conn::error_status(&e).unwrap_or(status::CONNECTION_FAILED);
            eprintln!("Command failed: {}", status::name(code));
            return if isup { 0 } else { code };
        }
    };
    let reply = match bus.invoke_status(id, method, args.payload(), 30_000) {
        Ok(reply) => reply,
        Err(e) => {
            let code = conn::error_status(&e).unwrap_or(status::CONNECTION_FAILED);
            eprintln!("Command failed: {}", status::name(code));
            return if isup { 0 } else { code };
        }
    };
    let data = reply.fields_view();
    if isup && reply.status == 0 {
        return match convert::fields_to_json(&data) {
            Ok(v) => status_code(&v),
            Err(_) => 1,
        };
    }
    if !reply.data.is_empty() {
        let mut bytes = Vec::new();
        if convert::append_fields_json(&data, &mut bytes).is_err()
            || pretty(&bytes, &mut io::stdout().lock()).is_err()
        {
            return 1;
        }
    }
    if reply.status == 0 {
        return 0;
    }
    let message = status::name(reply.status);
    let status = if io::stderr().is_terminal() {
        eprintln!("Command failed: {message}");
        reply.status
    } else {
        let request = if op == Op::Reload {
            String::new()
        } else if selector.is_empty() {
            "{ } ".into()
        } else {
            format!(
                "{{ \"device\": {} }} ",
                Json::Str(selector.into()).to_compact()
            )
        };
        eprintln!("Command failed: ubus call {path} {method} {request}({message})");
        -reply.status
    };
    // ash isup iterates zero keys after a failed status call and returns 0.
    if isup {
        0
    } else {
        status
    }
}

pub(crate) fn run() -> i32 {
    let mut args = std::env::args_os().skip(2);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(SCRIPT)) {
        return 2;
    }
    let Ok(command) = args.next().unwrap_or_default().into_string() else {
        return legacy();
    };
    let Ok(device) = args.next().unwrap_or_default().into_string() else {
        return legacy();
    };
    if schema::stock()
        || has_hooks(Path::new("/lib/wifi"))
        || !super::read(Path::new(SCRIPT)).is_ok_and(|src| {
            matches!(
                schema::hash(&src).as_str(),
                "53bcc62d36db3ba5d9ecaabcbe50f523" | "338ef4683b9061c4c76b34ebcfd82928"
            )
        })
    {
        return legacy();
    }
    if let Some(steps) = sequence(&command) {
        let mut result = 0;
        for &op in steps {
            result = invoke(op, &device, command == "isup");
        }
        return result;
    }
    if command == "config" {
        let root = Path::new("/");
        for (file, hash) in [
            (
                "/usr/share/hostap/wifi-detect.uc",
                "698d4bb8e2dc43447d4411725bc5df01",
            ),
            ("/lib/wifi/mac80211.uc", "8eac872fe36eb765b031d410f9bc091b"),
            (
                "/usr/share/hostap/common.uc",
                "a6f4c155b0d62e495332db1004114b26",
            ),
        ] {
            if schema::pinned(root, file, hash).is_none() {
                return legacy();
            }
        }
        return match detect::configure() {
            Ok(()) => 0,
            Err(_) => {
                eprintln!("wifi: configuration failed");
                1
            }
        };
    }
    if command == "detect" {
        eprintln!("WARNING: Wifi detect is deprecated. Use wifi config instead\nFor more information, see commit 5f8f8a366136a07df661e31decce2458357c167a");
    } else {
        println!("Usage: {SCRIPT} [config|up|down|reconf|reload|status|isup]\nenables (default), disables or configures devices not yet configured.");
    }
    1
}

#[cfg(test)]
pub(super) fn oracle(cases: &Json) {
    use std::fmt::Write as _;
    for row in cases.as_array().unwrap() {
        let text = |k| row.get(k).unwrap().as_str().unwrap();
        let cmd = text("command");
        let Some(steps) = sequence(cmd) else { continue };
        let mut trace = String::new();
        for &op in steps {
            let (path, method) = op.target();
            let args = request(op, text("device"));
            let fields = convert::fields_to_json(args.payload()).unwrap();
            let device = fields
                .get("device")
                .and_then(Json::as_str)
                .unwrap_or_default();
            writeln!(trace, "{path} {method} [{device}]").unwrap();
        }
        assert_eq!(trace, text("err"));
        let up = row.get("up").unwrap().clone();
        let state = |v| Json::Object(vec![("up".into(), v)]);
        let status = Json::Object(vec![
            ("radio0".into(), state(Json::Bool(true))),
            ("radio1".into(), state(up)),
        ]);
        let result = if cmd == "isup" {
            status_code(&status)
        } else {
            0
        };
        assert_eq!(row.get("code"), Some(&Json::Int(result.into())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caller_preserves_reload_order_and_scope() {
        use Op::*;
        for (cmd, expected) in [
            ("", vec![Down, Reload, Up]),
            ("up", vec![Down, Reload, Up]),
            ("reconf", vec![Reload, Reconf]),
            ("reload", vec![Reload]),
            ("isup", vec![Status]),
            ("down", vec![Down]),
        ] {
            assert_eq!(sequence(cmd), Some(&expected[..]));
        }
        assert_eq!(sequence("detect"), None);
    }
    #[test]
    fn formatting_ignores_escaped_quotes_and_preserves_empty_container_layout() {
        let mut out = vec![];
        pretty(br#"{"a":"b,\":{","c":[]}"#, &mut out).unwrap();
        assert_eq!(
            out,
            b"{\n\t\"a\": \"b,\\\":{\",\n\t\"c\": [\n\t\t\n\t]\n}\n"
        );
    }
}
