//! Synchronous WAN callback contract. There is deliberately no netifd
//! publication here: the configured -s consumer alone owns those effects.
use super::options::{Kind, by_code};
use super::wire::Packet;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::Write;
use std::net::Ipv4Addr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy)]
pub(super) enum Hook<'a> {
    Deconfig,
    LeaseFail,
    Bound(&'a Packet<'a>),
    Renew(&'a Packet<'a>),
    Nak(&'a Packet<'a>),
}

impl Hook<'_> {
    pub fn name(self) -> &'static str {
        match self {
            Self::Deconfig => "deconfig",
            Self::LeaseFail => "leasefail",
            Self::Bound(_) => "bound",
            Self::Renew(_) => "renew",
            Self::Nak(_) => "nak",
        }
    }

    /// The visitor copies the value if it must outlive the call. Non-UTF8
    /// strings remain octets up to the first NUL, as in the original exec.
    pub fn visit(self, device: &str, mut emit: impl FnMut(&str, &[u8])) {
        emit("interface", device.as_bytes());
        let packet = match self {
            Self::Deconfig | Self::LeaseFail => return,
            Self::Bound(p) | Self::Renew(p) | Self::Nak(p) => p,
        };
        let mut scratch = Vec::with_capacity(64);
        let mut unknown = String::new();
        for (code, data) in packet.fields() {
            if code == 1 && data.len() == 4 {
                let bits = data.iter().map(|b| b.count_ones()).sum::<u32>();
                scratch.clear();
                let _ = write!(scratch, "{bits}");
                emit("mask", &scratch);
            }
            scratch.clear();
            if let Some(spec) = by_code(code) {
                if spec.kind == Kind::Text {
                    emit(spec.name, safe_string(data));
                    continue;
                }
                render(&mut scratch, spec.kind, data);
                emit(spec.name, safe_string(&scratch));
            } else {
                hex(&mut scratch, data);
                unknown.clear();
                let _ = write!(unknown, "opt{code}");
                emit(&unknown, &scratch);
            }
        }
        for (name, addr) in [
            ("ip", packet.yiaddr),
            ("siaddr", packet.siaddr),
            ("giaddr", packet.gateway),
        ] {
            if name == "ip" || !addr.is_unspecified() {
                scratch.clear();
                let _ = write!(scratch, "{addr}");
                emit(name, &scratch);
            }
        }
        if let Some(f) = packet.file {
            emit("boot_file", safe_string(f));
        }
        if let Some(s) = packet.sname {
            emit("sname", safe_string(s));
        }
    }
}

fn safe_string(data: &[u8]) -> &[u8] {
    data.split(|&v| v == 0).next().unwrap_or_default()
}

fn separate(out: &mut Vec<u8>) {
    if !out.is_empty() {
        out.push(b' ');
    }
}

fn hex(out: &mut Vec<u8>, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.reserve(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize]);
        out.push(HEX[(b & 15) as usize]);
    }
}

fn ips(out: &mut Vec<u8>, src: &[u8]) {
    for &octets in src.as_chunks::<4>().0 {
        separate(out);
        let _ = write!(out, "{}", Ipv4Addr::from(octets));
    }
}

fn render(out: &mut Vec<u8>, kind: Kind, data: &[u8]) {
    match kind {
        Kind::Ip => ips(out, data),
        Kind::Pair => {
            for pair in data.as_chunks::<8>().0 {
                separate(out);
                let _ = write!(
                    out,
                    "{}/{}",
                    Ipv4Addr::new(pair[0], pair[1], pair[2], pair[3]),
                    Ipv4Addr::new(pair[4], pair[5], pair[6], pair[7])
                );
            }
        }
        Kind::Byte => {
            for b in data {
                separate(out);
                let _ = write!(out, "{b}");
            }
        }
        Kind::Short => {
            for &v in data.as_chunks::<2>().0 {
                separate(out);
                let _ = write!(out, "{}", u16::from_be_bytes(v));
            }
        }
        // BusyBox converts ntohl to unsigned long before formatting both.
        // On this image (LP64) even a negative timezone is rendered unsigned.
        Kind::Word | Kind::Offset => {
            for &v in data.as_chunks::<4>().0 {
                separate(out);
                let _ = write!(out, "{}", u32::from_be_bytes(v));
            }
        }
        Kind::Octets => hex(out, data),
        Kind::Text => out.extend_from_slice(data),
        Kind::Names => {
            if domains(out, data).is_none() {
                out.clear();
            }
        }
        Kind::Sip => match data {
            [0, names @ ..] => {
                if domains(out, names).is_none() {
                    out.clear();
                }
            }
            [1, addresses @ ..] => ips(out, addresses),
            _ => {}
        },
        Kind::Classless => routes(out, data),
        Kind::SixRd => {
            if data.len() < 22 || data[0] > 32 || u16::from(data[1]) + 32 - u16::from(data[0]) > 128
            {
                return;
            }
            let _ = write!(out, "{} {} ", data[0], data[1]);
            for (i, pair) in data[2..18].as_chunks::<2>().0.iter().enumerate() {
                if i != 0 {
                    out.push(b':');
                }
                hex(out, pair);
            }
            ips(out, &data[18..]);
        }
    }
}

fn routes(out: &mut Vec<u8>, mut input: &[u8]) {
    while let Some((&len, rest)) = input.split_first() {
        let n = usize::from(len.div_ceil(8));
        if n > 4 || rest.len() < n + 4 {
            break;
        }
        let mut addr = [0; 4];
        addr[..n].copy_from_slice(&rest[..n]);
        separate(out);
        let _ = write!(out, "{}/{len}", Ipv4Addr::from(addr));
        ips(out, &rest[n..n + 4]);
        input = &rest[n + 4..];
    }
}

/// RFC 3397 offsets are relative to the concatenated option. Bound both
/// depth and output per BusyBox's resolver; never chase a forward pointer.
fn domains(out: &mut Vec<u8>, data: &[u8]) -> Option<()> {
    let mut next = 0;
    while next < data.len() {
        let mut cursor = next;
        let mut resume = None;
        let mut depth = 0;
        let mut first = true;
        loop {
            let n = usize::from(*data.get(cursor)?);
            if n == 0 {
                next = resume.unwrap_or(cursor + 1);
                break;
            }
            if n & 0xc0 == 0xc0 {
                let target = ((n & 0x3f) << 8) | usize::from(*data.get(cursor + 1)?);
                if target >= cursor || depth >= 6 {
                    return None;
                }
                depth += 1;
                resume.get_or_insert(cursor + 2);
                cursor = target;
                continue;
            }
            if n > 63 || out.len() + n + 1 > 1025 * 6 {
                return None;
            }
            if first {
                separate(out);
                first = false;
            } else {
                out.push(b'.');
            }
            out.extend_from_slice(data.get(cursor + 1..cursor + 1 + n)?);
            cursor += 1 + n;
        }
    }
    Some(())
}

pub(super) fn callback(script: &Path, interface: &str, hook: Hook<'_>) -> Command {
    let mut cmd = Command::new(script);
    cmd.arg(hook.name());
    hook.visit(interface, |key, value| {
        cmd.env(key, OsStr::from_bytes(value));
    });
    cmd
}
