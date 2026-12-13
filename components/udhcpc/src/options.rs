//! The installed image's option vocabulary. A numeric -x code is always
//! octets, even when the same option has a typed symbolic name.
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Ip,
    Pair,
    Byte,
    Short,
    Word,
    Offset,
    Text,
    Names,
    Sip,
    Classless,
    SixRd,
    Octets,
}

use Kind::*;

#[derive(Clone, Copy)]
pub(super) struct Spec {
    pub code: u8,
    pub name: &'static str,
    pub kind: Kind,
}

impl Spec {
    const fn new(code: u8, name: &'static str, kind: Kind) -> Self {
        Self { code, name, kind }
    }

    fn list(self) -> bool {
        // A numeric -x does not inherit the named type's LIST flag.
        self.kind != Octets && matches!(self.code, 3 | 6 | 9 | 33 | 41 | 42 | 44 | 119 | 121 | 249)
    }
}

// Sorted as in OpenWrt's BusyBox build, with RFC3397 on and 802.1Q off.
// Unknown options, including the message type, are exported as optN.
pub(super) const NAMES: &[Spec] = &[
    Spec::new(1, "subnet", Ip),
    Spec::new(2, "timezone", Offset),
    Spec::new(3, "router", Ip),
    Spec::new(6, "dns", Ip),
    Spec::new(9, "lprsrv", Ip),
    Spec::new(12, "hostname", Text),
    Spec::new(13, "bootsize", Short),
    Spec::new(15, "domain", Text),
    Spec::new(16, "swapsrv", Ip),
    Spec::new(17, "rootpath", Text),
    Spec::new(23, "ipttl", Byte),
    Spec::new(26, "mtu", Short),
    Spec::new(28, "broadcast", Ip),
    Spec::new(33, "routes", Pair),
    Spec::new(40, "nisdomain", Text),
    Spec::new(41, "nissrv", Ip),
    Spec::new(42, "ntpsrv", Ip),
    Spec::new(44, "wins", Ip),
    Spec::new(51, "lease", Word),
    Spec::new(54, "serverid", Ip),
    Spec::new(56, "message", Text),
    Spec::new(60, "vendor", Text),
    Spec::new(66, "tftp", Text),
    Spec::new(67, "bootfile", Text),
    Spec::new(100, "tzstr", Text),
    Spec::new(101, "tzdbstr", Text),
    Spec::new(119, "search", Names),
    Spec::new(120, "sipsrv", Sip),
    Spec::new(121, "staticroutes", Classless),
    Spec::new(209, "pxeconffile", Text),
    Spec::new(210, "pxepathprefix", Text),
    Spec::new(211, "reboottime", Word),
    Spec::new(212, "ip6rd", SixRd),
    Spec::new(249, "msstaticroutes", Classless),
    Spec::new(252, "wpad", Text),
];

pub(super) fn by_code(code: u8) -> Option<Spec> {
    let i = NAMES.binary_search_by_key(&code, |s| s.code).ok()?;
    Some(NAMES[i])
}

pub(super) fn by_name(name: &[u8]) -> Result<Spec, String> {
    if let Some(code @ 0..=254) = unsigned(name) {
        return Ok(Spec::new(code as u8, "", Octets));
    }
    NAMES
        .iter()
        .copied()
        .find(|s| s.name.as_bytes() == name)
        .ok_or_else(|| {
            format!(
                "unknown option '{}', known options: {}",
                String::from_utf8_lossy(name),
                NAMES.iter().map(|s| s.name).collect::<Vec<_>>().join(" ")
            )
        })
}

fn unsigned(s: &[u8]) -> Option<u32> {
    let (radix, digits) = match s {
        [b'0', b'x' | b'X', tail @ ..] => (16, tail),
        [b'0', _, ..] => (8, s),
        _ => (10, s),
    };
    let digits = std::str::from_utf8(digits).ok()?;
    u32::from_str_radix(digits, radix).ok()
}

// inet_aton-compatible CLI address forms, including abbreviated final parts.
// The packet decoder never calls a resolver or accepts address strings.
pub(super) fn address(text: &[u8]) -> Option<Ipv4Addr> {
    let mut parts = text.split(|&b| b == b'.').peekable();
    let mut out = 0u32;
    let mut shift = 24usize;
    while let Some(part) = parts.next() {
        let n = unsigned(part)?;
        if parts.peek().is_none() {
            if n > (u32::MAX >> (24 - shift)) {
                return None;
            }
            return Some((out | n).into());
        }
        if n > 255 || shift == 0 {
            return None;
        }
        out |= n << shift;
        shift -= 8;
    }
    None
}

fn cli_ip(value: &[u8]) -> Result<[u8; 4], String> {
    address(value)
        .or_else(|| {
            let name = std::str::from_utf8(value).ok()?;
            (name, 0).to_socket_addrs().ok()?.find_map(|s| match s {
                SocketAddr::V4(v) => Some(*v.ip()),
                _ => None,
            })
        })
        .map(|v| v.octets())
        .ok_or_else(|| "invalid IPv4 option".into())
}

fn encoded_name(name: &[u8]) -> Result<Vec<u8>, String> {
    let name = name.strip_suffix(b".").unwrap_or(name);
    if name.len() > 253 {
        return Err("domain too long".into());
    }
    let mut dst = Vec::with_capacity(name.len() + 2);
    for label in name.split(|&c| c == b'.') {
        if !(1..=63).contains(&label.len()) {
            return Err("invalid DNS label".into());
        }
        dst.push(label.len() as u8);
        dst.extend(label.iter().map(u8::to_ascii_lowercase));
    }
    dst.push(0);
    Ok(dst)
}

fn octets(s: &[u8]) -> Result<Vec<u8>, String> {
    let mut s = s.trim_ascii();
    if let [quote @ (b'\'' | b'"'), value @ .., closing] = s
        && quote == closing
    {
        return Ok(value[..value.len().min(254)].to_vec());
    }
    let hex = |b: u8| {
        (b as char)
            .to_digit(16)
            .map(|d| d as u8)
            .ok_or("malformed hex option")
    };
    let mut out = Vec::with_capacity((s.len() / 2).min(255));
    while let Some((&hi, tail)) = s.split_first() {
        if out.len() == 255 {
            return Err("hex option too long".into());
        }
        let mut b = hex(hi)?;
        s = tail;
        if let Some((&lo, rest)) = s.split_first()
            && lo != b':'
        {
            b = (b << 4) | hex(lo)?;
            s = rest;
        }
        out.push(b);
        s = s.strip_prefix(b":").unwrap_or(s);
    }
    Ok(out)
}

fn value<'a>(
    spec: Spec,
    first: &'a [u8],
    rest: &mut impl Iterator<Item = &'a [u8]>,
) -> Result<Vec<u8>, String> {
    let number = || unsigned(first).ok_or("invalid numeric option");
    let gateway = |s: &'a [u8]| {
        cli_ip(
            s.trim_ascii_start()
                .strip_prefix(b"/")
                .or_else(|| s.strip_prefix(b"-"))
                .unwrap_or(s),
        )
    };
    Ok(match spec.kind {
        Ip => cli_ip(first)?.to_vec(),
        Text => first[..first.len().min(254)].to_vec(),
        Byte => vec![number()? as u8],
        Short => (number()? as u16).to_be_bytes().to_vec(),
        Word => number()?.to_be_bytes().to_vec(),
        Offset => {
            let signed = if let Some(v) = first.strip_prefix(b"-") {
                unsigned(v)
                    .filter(|v| *v <= 0x8000_0000)
                    .ok_or("invalid time offset")?
                    .wrapping_neg()
            } else {
                number()?
            };
            signed.to_be_bytes().to_vec()
        }
        Names => encoded_name(first)?,
        Pair => {
            let mut out = cli_ip(first)?.to_vec();
            out.extend(gateway(rest.next().ok_or("missing gateway")?)?);
            out
        }
        Classless => {
            let (prefix, len) = first.split_at(
                first
                    .iter()
                    .position(|&b| b == b'/')
                    .ok_or("missing route mask")?,
            );
            let len = std::str::from_utf8(&len[1..])
                .ok()
                .and_then(|v| v.parse::<u8>().ok())
                .filter(|n| *n <= 32)
                .ok_or("invalid route mask")?;
            let mut out = vec![len];
            out.extend_from_slice(&cli_ip(prefix)?[..usize::from(len.div_ceil(8))]);
            out.extend(gateway(rest.next().ok_or("missing route gateway")?)?);
            out
        }
        // BusyBox accepts these names for -O and decoding, but has no named
        // text encoder. Use numeric -x 120:... / 212:... to send either.
        SixRd | Sip => Vec::new(),
        Octets => octets(first)?,
    })
}

pub(super) type Fields = Vec<(u8, Vec<u8>)>;

/// Encode one cumulative -x. Keep the first scalar; append list elements,
/// in argument order, only if the total still fits the upstream single TLV.
pub(super) fn insert(fields: &mut Fields, mut input: &[u8]) -> Result<(), String> {
    let delim = |b: &u8| matches!(b, b' ' | b'\t' | b'=' | b':');
    while input.first().is_some_and(delim) {
        input = &input[1..];
    }
    let split = input
        .iter()
        .position(delim)
        .ok_or("expected -x NAME:VALUE")?;
    let spec = by_name(&input[..split])?;
    if spec.code == 0 {
        return Err("padding cannot carry an option".into());
    }
    let raw = &input[split + 1..];
    let mut words = raw
        .split(|b| matches!(b, b',' | b' ' | b'\t'))
        .filter(|part| !part.is_empty());
    let mut item = if spec.kind == Octets {
        Some(raw)
    } else {
        words.next()
    };
    while let Some(first) = item {
        let bytes = value(spec, first, &mut words)?;
        if bytes.is_empty() {
            break;
        }
        match fields.binary_search_by_key(&spec.code, |v| v.0) {
            Ok(i) if spec.list() && fields[i].1.len() + bytes.len() < 255 => {
                fields[i].1.extend(bytes)
            }
            Ok(_) => {}
            Err(i) => fields.insert(i, (spec.code, bytes)),
        }
        if !spec.list() {
            break;
        }
        item = words.next();
    }
    Ok(())
}
