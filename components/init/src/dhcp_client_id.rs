//! Pick the client ID before the existing setup wrapper assembles argv.
use crate::{dhcp_hex, iaid};
use owrt_uci::{Context, Ptr, ops, show::Show};
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::process::Command;

pub const ACTION: &str = "--dhcp-select-id";
const DEFAULT: &[u8] = b"network.@globals[0].dhcp_default_duid";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Version {
    V4,
    V6,
}

impl Version {
    fn tag(self) -> &'static str {
        match self {
            Self::V4 => "dhcp",
            Self::V6 => "dhcpv6",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Warning {
    Client,
    Default,
}

impl Warning {
    pub(super) fn text(self) -> &'static [u8] {
        match self {
            Self::Client => b": ignoring invalid clientid value",
            Self::Default => b": ignoring invalid dhcp_default_duid value",
        }
    }
}

pub(super) fn choose(
    version: Version,
    interface: &[u8],
    mode: &[u8],
    configured: &[u8],
    duid: impl FnOnce() -> Option<Vec<u8>>,
    mut warn: impl FnMut(Warning),
) -> Vec<u8> {
    match mode {
        b"hardware" => return Vec::new(),
        b"none" if version == Version::V4 => return b"-C".to_vec(),
        b"global" => {}
        _ if configured.is_empty() => {}
        _ => match dhcp_hex::normalize(configured) {
            Some(client) => return client,
            None => warn(Warning::Client),
        },
    }
    // The v4 default uses an interface-specific IAID; v6 can read a global
    // DUID even when a caller provided no interface name.
    if version == Version::V4 && interface.is_empty() {
        return Vec::new();
    }
    let Some(value) = duid().filter(|value| !value.is_empty()) else {
        return Vec::new();
    };
    let Some(duid) = dhcp_hex::normalize(&value) else {
        warn(Warning::Default);
        return Vec::new();
    };
    if version == Version::V6 {
        return duid;
    }
    let mut client = Vec::with_capacity(2 + 8 + duid.len());
    client.extend(b"ff");
    client.extend(iaid::hex(interface));
    client.extend(duid);
    client
}

fn global(ctx: &mut Context<'_>) -> Option<Vec<u8>> {
    let mut ptr = Ptr::default();
    ops::lookup_ptr(ctx, &mut ptr, Some(DEFAULT), true).ok()?;
    let value = &ctx.root[ptr.p?].sections[ptr.s?].options[ptr.o?].value;
    let mut bytes = Vec::new();
    Show::new(true, b" ").value(&mut bytes, value, false);
    bytes.truncate(
        bytes
            .iter()
            .rposition(|byte| *byte != b'\n')
            .map_or(0, |index| index + 1),
    );
    Some(bytes)
}

pub(super) fn configured_duid() -> Option<Vec<u8>> {
    let mut ctx = Context::new();
    if let Some(directory) = std::env::var("UCI_CONFIG_DIR")
        .ok()
        .filter(|dir| !dir.is_empty())
    {
        ctx.set_confdir(&directory);
    }
    global(&mut ctx)
}

pub(super) fn log_warning(tag: &str, iface: &[u8], message: &[u8]) {
    let message = OsString::from_vec([iface, message].concat());
    let _ = Command::new("/usr/bin/logger")
        .args(["-p", "warn", "-t", tag, "--"])
        .arg(message)
        .status();
}

fn warning(version: Version, iface: &[u8], warning: Warning) {
    log_warning(version.tag(), iface, warning.text());
}

fn write_choice(
    args: [OsString; 4],
    mut stdout: impl Write,
    duid: impl FnOnce() -> Option<Vec<u8>>,
    warn: impl FnMut(Version, &[u8], Warning),
) -> io::Result<u8> {
    let [version, iface, mode, configured] = args;
    let version = match version.as_bytes() {
        b"v4" => Version::V4,
        b"v6" => Version::V6,
        _ => return Err(io::Error::other("expected v4 or v6 identity")),
    };
    let iface = iface.as_bytes();
    let mut warn = warn;
    let identity = choose(
        version,
        iface,
        mode.as_bytes(),
        configured.as_bytes(),
        duid,
        |value| {
            warn(version, iface, value);
        },
    );
    stdout.write_all(&identity)?;
    stdout.flush()?;
    Ok(0)
}

pub fn run(argv: impl IntoIterator<Item = OsString>) -> io::Result<u8> {
    let args: [OsString; 4] = argv
        .into_iter()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| io::Error::other("expected VERSION INTERFACE MODE CLIENT_ID"))?;
    write_choice(args, io::stdout().lock(), configured_duid, warning)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn production_dispatch_matches_modes_warnings_and_lazy_fallback() {
        #[derive(Debug, PartialEq, Eq)]
        enum Step {
            Read,
            Client,
            Default,
        }
        let cases = [
            (
                "auto",
                "CA:FE",
                "00:04-AA",
                ["cafe", "cafe"],
                [false, false],
                None,
            ),
            (
                "auto",
                "CA--FE",
                "00:04-AA",
                ["ffbc6680c10004aa", "0004aa"],
                [true, true],
                Some(Warning::Client),
            ),
            (
                "auto",
                "",
                "00:04-AA",
                ["ffbc6680c10004aa", "0004aa"],
                [true, true],
                None,
            ),
            (
                "global",
                "CA:FE",
                "00:04-AA",
                ["ffbc6680c10004aa", "0004aa"],
                [true, true],
                None,
            ),
            (
                "hardware",
                "CA:FE",
                "00:04-AA",
                ["", ""],
                [false, false],
                None,
            ),
            (
                "none",
                "CA:FE",
                "00:04-AA",
                ["-C", "cafe"],
                [false, false],
                None,
            ),
            ("auto", "", "", ["", ""], [true, true], None),
            (
                "global",
                "CA:FE",
                "bad",
                ["", ""],
                [true, true],
                Some(Warning::Default),
            ),
        ];
        for (mode, manual, global, outputs, reads, expected) in cases {
            for (index, tag) in ["v4", "v6"].into_iter().enumerate() {
                let mut out = Vec::new();
                let trace = RefCell::new(Vec::new());
                assert_eq!(
                    write_choice(
                        [tag, "wan", mode, manual].map(OsString::from),
                        &mut out,
                        || {
                            trace.borrow_mut().push(Step::Read);
                            Some(global.as_bytes().to_vec())
                        },
                        |version, iface, warning| {
                            assert_eq!(version.tag(), ["dhcp", "dhcpv6"][index]);
                            assert_eq!(iface, b"wan");
                            trace.borrow_mut().push(match warning {
                                Warning::Client => Step::Client,
                                Warning::Default => Step::Default,
                            });
                        }
                    )
                    .unwrap(),
                    0
                );
                assert_eq!(out, outputs[index].as_bytes());
                let expected_trace: &[Step] = match (reads[index], expected) {
                    (false, None) => &[],
                    (true, None) => &[Step::Read],
                    (true, Some(Warning::Client)) => &[Step::Client, Step::Read],
                    (true, Some(Warning::Default)) => &[Step::Read, Step::Default],
                    _ => panic!("invalid test vector"),
                };
                assert_eq!(trace.borrow().as_slice(), expected_trace);
            }
        }
        let trace = RefCell::new(Vec::new());
        write_choice(
            ["v4", "wan", "auto", "bad"].map(OsString::from),
            &mut Vec::new(),
            || {
                trace.borrow_mut().push("read");
                Some(b"bad".to_vec())
            },
            |_, _, event| {
                trace.borrow_mut().push(match event {
                    Warning::Client => "client",
                    Warning::Default => "default",
                })
            },
        )
        .unwrap();
        assert_eq!(trace.into_inner(), ["client", "read", "default"]);
    }

    #[test]
    fn typed_uci_lookup_uses_first_globals_and_legacy_get_rendering() {
        let cases: &[(&str, Option<&[u8]>)] = &[
            (
                "config globals first\n option dhcp_default_duid '00:04-AA'\nconfig globals second\n option dhcp_default_duid BB\n",
                Some(b"00:04-AA"),
            ),
            (
                "config globals first\n list dhcp_default_duid AA\n list dhcp_default_duid BB\n",
                Some(b"AA BB"),
            ),
            (
                "config globals first\n list dhcp_default_duid 'AA BB'\n",
                Some(b"'AA BB'"),
            ),
            (
                "config globals first\nconfig globals second\n option dhcp_default_duid BB\n",
                None,
            ),
        ];
        for (config, expected) in cases {
            let mut ctx = Context::new();
            owrt_uci::parse::import(
                &mut ctx,
                &mut config.as_bytes(),
                Some("network"),
                None,
                true,
            )
            .unwrap();
            assert_eq!(global(&mut ctx).as_deref(), *expected);
        }
    }
}
