//! netifd command transactions. Presence is a lookup of the per-interface
//! object; the action itself always goes to the aggregate interface object.

use owrt_ubus::{BlobBuf, Connection, Reply, conn, convert, json::Json, status};
use std::io::{self, IsTerminal, Write};

const PREFIX: &str = "network.interface.";
// Default timeout of the ubus command in the reference image.
const TIMEOUT_MS: i32 = 30_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Op<'a> {
    Reload,
    Device(&'a str),
    Status(&'a str),
    Up(&'a str),
    Down(&'a str),
}

impl<'a> Op<'a> {
    fn target(self) -> (&'static str, &'static str, Option<(&'static str, &'a str)>) {
        match self {
            Self::Reload => ("network", "reload", None),
            Self::Device(dev) => ("network.device", "status", Some(("name", dev))),
            Self::Status(iface) => ("network.interface", "status", Some(("interface", iface))),
            Self::Up(iface) => ("network.interface", "up", Some(("interface", iface))),
            Self::Down(iface) => ("network.interface", "down", Some(("interface", iface))),
        }
    }
}

fn indent(out: &mut impl Write, level: usize) -> io::Result<()> {
    // libubox caps indentation at 16 tabs even for deeper nested tables.
    out.write_all(&b"\n\t\t\t\t\t\t\t\t\t\t\t\t\t\t\t\t"[..1 + level.min(16)])
}

fn pretty(out: &mut impl Write, value: &Json, level: usize) -> io::Result<()> {
    let (begin, end) = match value {
        Json::Array(_) => (b'[', b']'),
        Json::Object(_) => (b'{', b'}'),
        _ => return out.write_all(&value.to_bytes()),
    };
    out.write_all(&[begin])?;
    // Empty containers retain their inner newline in the upstream CLI.
    indent(out, level + 1)?;
    let mut write_item = |index: usize, key: Option<&str>, v: &Json| -> io::Result<()> {
        if index != 0 {
            out.write_all(b",")?;
            indent(out, level + 1)?;
        }
        if let Some(k) = key {
            out.write_all(&Json::Str(k.into()).to_bytes())?;
            out.write_all(b": ")?;
        }
        pretty(out, v, level + 1)
    };
    match value {
        Json::Object(fields) => {
            for (i, (k, v)) in fields.iter().enumerate() {
                write_item(i, Some(k), v)?;
            }
        }
        Json::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                write_item(i, None, v)?;
            }
        }
        _ => {}
    }
    indent(out, level)?;
    out.write_all(&[end])
}

#[derive(Default)]
struct Bus(Option<Connection>);

impl Bus {
    fn connect(&mut self) -> io::Result<&mut Connection> {
        if self.0.is_none() {
            self.0 = Some(Connection::connect(None)?);
        }
        self.0
            .as_mut()
            .ok_or_else(|| io::Error::other("ubus unavailable"))
    }

    fn interfaces(&mut self, selector: &str) -> Vec<String> {
        let path = format!("{PREFIX}{selector}");
        match self
            .connect()
            .and_then(|b| b.lookup(Some(&path), TIMEOUT_MS))
        {
            Ok(items) => items
                .into_iter()
                .filter_map(|row| row.path.strip_prefix(PREFIX).map(str::to_owned))
                .collect(),
            Err(_) => {
                self.0 = None;
                Vec::new()
            }
        }
    }

    fn invoke(&mut self, op: Op<'_>, out: &mut impl Write, err: &mut impl Write) -> io::Result<u8> {
        let (path, method, field) = op.target();
        let mut args = BlobBuf::new();
        if let Some((key, value)) = field {
            args.msg_string(key, value);
        }
        let Ok(conn) = self.connect() else {
            writeln!(err, "Failed to connect to ubus")?;
            return Ok(255);
        };
        let request = conn
            .lookup_id(path, TIMEOUT_MS)
            .and_then(|id| conn.invoke_status(id, method, args.payload(), TIMEOUT_MS));
        let reply = match request {
            Ok(reply) => reply,
            Err(e) => {
                // A failed operation is never replayed. A later *different*
                // operation can reconnect, just as a new CLI process would.
                self.0 = None;
                let code = conn::error_status(&e).unwrap_or(status::CONNECTION_FAILED);
                writeln!(err, "Command failed: {}", status::name(code))?;
                return Ok(code as u8);
            }
        };
        display(&reply, op, out, err, io::stderr().is_terminal())
    }
}

fn display(
    reply: &Reply,
    op: Op<'_>,
    out: &mut impl Write,
    err: &mut impl Write,
    tty: bool,
) -> io::Result<u8> {
    if !reply.data.is_empty() {
        let data = convert::fields_to_json(&reply.fields_view()).map_err(io::Error::other)?;
        pretty(out, &data, 0)?;
        writeln!(out)?;
    }
    if reply.status == 0 {
        return Ok(0);
    }
    let reason = status::name(reply.status);
    if tty {
        writeln!(err, "Command failed: {reason}")?;
        return Ok(reply.status as u8);
    }
    let (obj, method, field) = op.target();
    write!(err, "Command failed: ubus call {obj} {method} ")?;
    if let Some((key, value)) = field {
        let space = if matches!(op, Op::Device(_)) { "" } else { " " };
        write!(
            err,
            "{{ \"{key}\"{space}: {} }} ",
            Json::Str(value.into()).to_compact()
        )?;
    }
    writeln!(err, "({reason})")?;
    if reply.status == status::INVALID_ARGUMENT {
        err.write_all(include_bytes!("ubus-usage.txt"))?;
        writeln!(err)?;
    }
    Ok((reply.status as u8).wrapping_neg())
}

fn change<'a>(
    iface: &'a str,
    up: bool,
    mut call: impl FnMut(Op<'a>) -> io::Result<u8>,
) -> io::Result<u8> {
    let down = call(Op::Down(iface))?;
    if up { call(Op::Up(iface)) } else { Ok(down) }
}

pub(super) fn run(
    program: &str,
    name: &str,
    args: &[&str],
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<u8> {
    let mut bus = Bus::default();
    let first = args.first().copied().unwrap_or_default();
    if matches!(name, "devstatus" | "ifstatus") && first.is_empty() {
        let kind = if name == "devstatus" {
            "device"
        } else {
            "interface"
        };
        writeln!(out, "Usage: {program} <{kind}>")?;
        return Ok(1);
    }
    if name == "devstatus" {
        return bus.invoke(Op::Device(first), out, err);
    }
    let up = name == "ifup";
    if up {
        bus.invoke(Op::Reload, out, err)?;
    }
    if name != "ifstatus" && first == "-a" {
        let mut last = 0;
        for iface in bus.interfaces("*") {
            last = change(&iface, up, |op| bus.invoke(op, out, err))?;
        }
        return Ok(last);
    }
    // ubus list accepts trailing wildcards; call still receives the literal selector.
    if bus.interfaces(first).is_empty() {
        writeln!(out, "Interface {first} not found")?;
        // ip hotplug callers rely on the original shell's bare 'exit'
        // following a successful echo. ifstatus explicitly uses exit 1.
        return Ok(u8::from(name == "ifstatus"));
    }
    if name == "ifstatus" {
        return bus.invoke(Op::Status(first), out, err);
    }
    change(first, up, |op| bus.invoke(op, out, err))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn up_still_runs_after_a_status_failure_not_a_failed_output_stream() {
        let mut ops = Vec::new();
        assert_eq!(
            change("wan", true, |op| {
                ops.push(op);
                Ok(if ops.len() == 1 { 254 } else { 6 })
            })
            .unwrap(),
            6
        );
        assert_eq!(ops, [Op::Down("wan"), Op::Up("wan")]);
        ops.clear();
        assert!(
            change("wan", true, |op| {
                ops.push(op);
                Err(io::ErrorKind::BrokenPipe.into())
            })
            .is_err()
        );
        assert_eq!(ops, [Op::Down("wan")]);
    }

    #[test]
    fn empty_array_and_quoted_field() {
        let v = Json::Object(vec![("a\"b".into(), Json::Array(Vec::new()))]);
        let mut out = Vec::new();
        pretty(&mut out, &v, 0).unwrap();
        assert_eq!(out, b"{\n\t\"a\\\"b\": [\n\t\t\n\t]\n}");
    }
}
