//! Construct the DHCPv6 option-request arguments before the existing launch.
use crate::wire;
use owrt_ubus::{BlobBuf, json::Json};
use std::io;
#[cfg(test)]
use std::io::Write;

fn present(snapshot: &Json, name: &str) -> bool {
    match snapshot.get(name) {
        None | Some(Json::Null) => false,
        Some(Json::Str(value)) => !value.is_empty(),
        Some(Json::Bytes(value)) => !value.is_empty(),
        // jshn renders boolean false and numeric zero as nonempty "0";
        // containers are named even when empty.
        Some(_) => true,
    }
}

pub(super) fn options(
    explicit: &[u8],
    handlers: impl FnOnce() -> io::Result<Json>,
) -> io::Result<Vec<Vec<u8>>> {
    fn append(out: &mut Vec<Vec<u8>>, code: &str) {
        out.push([b"-r", code.as_bytes()].concat());
    }
    let explicit = std::str::from_utf8(explicit)
        .map_err(|_| io::Error::other("invalid DHCPv6 request options"))?;
    let mut out = Vec::new();
    for code in explicit
        .split([' ', '\t', '\n'])
        .filter(|code| !code.is_empty())
    {
        // Retain original decimal spelling on the way to the client (e.g.
        // +23 and 023); do not assemble arbitrary shell-split options.
        if !code.split(',').all(|part| part.parse::<u16>().is_ok()) {
            return Err(io::Error::other("invalid DHCPv6 request option code"));
        }
        append(&mut out, code);
    }

    // Handler discovery is best-effort; retain explicit options if unavailable.
    if let Ok(snapshot) = handlers() {
        if present(&snapshot, "dslite") {
            append(&mut out, "64");
        }
        if present(&snapshot, "map") {
            for code in ["94", "95", "96"] {
                append(&mut out, code);
            }
        }
    }

    Ok(out)
}

pub(super) fn handlers() -> io::Result<Json> {
    wire::request("network", "get_proto_handlers", &BlobBuf::new())
}

#[cfg(test)]
fn write_options(
    explicit: &[u8],
    handlers: impl FnOnce() -> io::Result<Json>,
    mut stdout: impl Write,
) -> io::Result<u8> {
    stdout.write_all(&options(explicit, handlers)?.join(&b' '))?;
    stdout.flush()?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json;

    #[test]
    fn exact_original_presence_and_duplicate_order() {
        let cases = [
            ("{}", ""),
            (r#"{"dslite":{}}"#, " -r64"),
            (r#"{"map":{}}"#, " -r94 -r95 -r96"),
            (r#"{"map":{},"dslite":{}}"#, " -r64 -r94 -r95 -r96"),
            (r#"{"map":[],"dslite":"yes"}"#, " -r64 -r94 -r95 -r96"),
            (r#"{"map":false,"dslite":false}"#, " -r64 -r94 -r95 -r96"),
            (r#"{"map":0,"dslite":0}"#, " -r64 -r94 -r95 -r96"),
            (r#"{"map":null,"dslite":null}"#, ""),
            (r#"{"map":"","dslite":""}"#, ""),
        ];
        for (handlers, extra) in cases {
            let mut out = Vec::new();
            assert_eq!(
                write_options(
                    b"23 64 23 95",
                    || Ok(json::parse(handlers).unwrap()),
                    &mut out
                )
                .unwrap(),
                0
            );
            assert_eq!(out, format!("-r23 -r64 -r23 -r95{extra}").as_bytes());
        }
    }

    #[test]
    fn discovery_failure_leaves_explicit_and_malformed_input_never_writes_or_reads() {
        let mut out = Vec::new();
        assert_eq!(
            write_options(
                b"\t023\n+23 65535 23,64,23 ",
                || Err(io::ErrorKind::NotFound.into()),
                &mut out
            )
            .unwrap(),
            0
        );
        assert_eq!(out, b"-r023 -r+23 -r65535 -r23,64,23");
        for bad in [
            b"23 -r64".as_slice(),
            b"65536",
            b"\xff",
            b"23 0x40",
            b"23 *",
        ] {
            out.clear();
            assert!(
                write_options(
                    bad,
                    || panic!("invalid configured list must not query netifd"),
                    &mut out
                )
                .is_err()
            );
            assert!(out.is_empty());
        }
    }
}
