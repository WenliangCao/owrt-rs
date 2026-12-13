//! Network byte order and length-checked variable-length encodings.
//! No casts of byte slices to native records (including nested IA and S46 options).
use std::net::Ipv6Addr;

pub(crate) const MAX_STATE: usize = 1024; // upstream per collection limit, not a packet limit
pub(crate) const PORTAL_OPEN: &[u8] = b"urn:ietf:params:capport:unrestricted";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct Iaid(pub u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Prefix {
    network: Ipv6Addr,
    length: u8,
}

impl Prefix {
    pub fn new(address: Ipv6Addr, length: u8) -> Option<Self> {
        if length > 128 {
            return None;
        }
        let mask = u128::MAX
            .checked_shl(128 - u32::from(length))
            .unwrap_or_default();
        Some(Self {
            network: Ipv6Addr::from(u128::from(address) & mask),
            length,
        })
    }
    pub fn len(self) -> u8 {
        self.length
    }
    pub fn ip(self) -> Ipv6Addr {
        self.network
    }
    pub fn partial(length: u8, bytes: &[u8]) -> Option<Self> {
        let mut addr = [0; 16];
        let n = usize::from(length).div_ceil(8);
        addr.get_mut(..n)?.copy_from_slice(bytes.get(..n)?);
        Self::new(addr.into(), length)
    }
}
impl std::fmt::Display for Prefix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.network, self.length)
    }
}

/// Monotonic milliseconds. This is neither wall time nor a lifetime.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, PartialOrd, Ord)]
pub(crate) struct Time(pub u64);
impl Time {
    pub fn seconds(self) -> u64 {
        self.0 / 1000
    }
    pub fn later(self, ms: u64) -> Self {
        Self(self.0.saturating_add(ms))
    }
    pub fn since(self, t: Self) -> u64 {
        self.0.saturating_sub(t.0)
    }
}
/// An absolute deadline. DHCP/RA lifetimes are specified in whole seconds;
/// preserve the upstream single monotonic epoch, even across sparse updates.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) struct Deadline(u64);
impl Deadline {
    pub const NEVER: Self = Self(u64::MAX);
    pub fn after(now: Time, seconds: u32) -> Self {
        if seconds == u32::MAX {
            Self::NEVER
        } else {
            Self(now.seconds() + u64::from(seconds))
        }
    }
    pub fn remaining(self, now: Time) -> u32 {
        u32::try_from(self.0.saturating_sub(now.seconds())).unwrap_or(u32::MAX)
    }
    pub fn at(self) -> Time {
        Time(self.0.saturating_mul(1000))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Lifetimes {
    pub preferred: Deadline,
    pub valid: Deadline,
}
impl Lifetimes {
    pub fn new(now: Time, preferred: u32, valid: u32) -> Option<Self> {
        (preferred <= valid).then(|| Self {
            preferred: Deadline::after(now, preferred),
            valid: Deadline::after(now, valid),
        })
    }
}
pub(crate) fn at<const N: usize>(data: &[u8], offset: usize) -> Option<[u8; N]> {
    data.get(offset..)?.first_chunk().copied()
}
pub(crate) fn u16be(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(at(data, offset)?))
}
pub(crate) fn u32be(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(at(data, offset)?))
}
pub(crate) fn ip(data: &[u8], offset: usize) -> Option<Ipv6Addr> {
    Some(Ipv6Addr::from(at::<16>(data, offset)?))
}
pub(crate) fn ips(data: &[u8]) -> impl Iterator<Item = Ipv6Addr> + '_ {
    data.as_chunks::<16>().0.iter().copied().map(Ipv6Addr::from)
}

/// Validated complete DHCP option sequence with borrowed payloads.
#[derive(Clone, Copy)]
pub(crate) struct Options<'a>(&'a [u8]);
impl<'a> Options<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let mut rest = bytes;
        while !rest.is_empty() {
            rest = rest.get(4 + usize::from(u16be(rest, 2)?)..)?;
        }
        Some(Self(bytes))
    }
    pub fn first(self, code: u16) -> Option<&'a [u8]> {
        self.into_iter().find(|o| o.code == code).map(|o| o.data)
    }
}
pub(crate) struct OptionField<'a> {
    pub code: u16,
    pub data: &'a [u8],
    pub raw: &'a [u8],
}
impl<'a> Iterator for Options<'a> {
    type Item = OptionField<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let code = u16be(self.0, 0)?;
        let len = usize::from(u16be(self.0, 2)?);
        let (raw, rest) = self.0.split_at_checked(len + 4)?;
        self.0 = rest;
        Some(OptionField {
            code,
            data: &raw[4..],
            raw,
        })
    }
}

pub(crate) fn put(buf: &mut Vec<u8>, code: u16, data: &[u8]) {
    // All callers assemble one bounded option, not an arbitrary UDP stream.
    let len = u16::try_from(data.len()).expect("validated DHCPv6 option fits u16");
    buf.extend_from_slice(&code.to_be_bytes());
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(data);
}

pub(crate) fn hex(data: &[u8]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len() * 2);
    for &byte in data {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}
pub(crate) fn unhex(value: &str, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = value.bytes().peekable();
    let mut out = Vec::new();
    while let Some(h) = bytes.next() {
        if out.len() == limit {
            return None;
        }
        let l = bytes.next()?;
        out.push((char::from(h).to_digit(16)? * 16 + char::from(l).to_digit(16)?) as u8);
        while bytes
            .next_if(|b| matches!(*b, b':' | b'-' | b'.' | b' ' | b'\t'))
            .is_some()
        {}
    }
    (!out.is_empty()).then_some(out)
}

/// RFC 1035 uncompressed wire labels (compression is not allowed in DHCP/ND).
pub(crate) fn pack_name(name: &str) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        buf.push(label.len() as u8);
        buf.extend_from_slice(label.as_bytes());
    }
    buf.push(0);
    (buf.len() <= 255).then_some(buf)
}
/// A bounded scratch buffer allows the RA cache to look up a repeated
/// domain without allocating an owned String on every advertisement.
pub(crate) fn name_into<'a, 'b>(
    bytes: &'a [u8],
    out: &'b mut [u8; 255],
) -> Option<(&'b str, &'a [u8])> {
    let mut used = 0;
    let mut rest = bytes;
    loop {
        let (&len, tail) = rest.split_first()?;
        if len > 63 || bytes.len() - tail.len() + usize::from(len) > 255 {
            return None;
        }
        if len == 0 {
            return Some((std::str::from_utf8(&out[..used]).ok()?, tail));
        }
        let (label, tail) = tail.split_at_checked(usize::from(len))?;
        if !label.iter().all(|c| c.is_ascii_graphic() && *c != b'.') {
            return None;
        }
        if used != 0 {
            *out.get_mut(used)? = b'.';
            used += 1
        }
        out.get_mut(used..used + label.len())?
            .copy_from_slice(label);
        used += label.len();
        rest = tail;
    }
}
pub(crate) fn names(mut data: &[u8]) -> impl Iterator<Item = String> + '_ {
    std::iter::from_fn(move || {
        let mut scratch = [0; 255];
        let (domain, rest) = name_into(data, &mut scratch)?;
        data = rest;
        (!domain.is_empty()).then(|| domain.to_owned())
    })
}
pub(crate) fn portal(data: &[u8]) -> Option<&str> {
    let value = data.split(|b| *b == 0).next()?;
    if value.is_empty() || value == PORTAL_OPEN || value.len() > MAX_STATE {
        return None;
    }
    std::str::from_utf8(value).ok()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deadline_never_wraps() {
        let end = Deadline::after(Time(999), 2);
        assert_eq!(end.remaining(Time(1001)), 1);
        assert_eq!(end.remaining(Time(7900)), 0);
        assert_eq!(
            Deadline::after(Time(0), u32::MAX).remaining(Time(u64::MAX)),
            u32::MAX
        );
        assert!(Lifetimes::new(Time(0), 10, 9).is_none());
    }
    #[test]
    fn options_require_complete_framing() {
        let raw = [0, 5, 0, 2, 1, 2, 0, 10, 0, 0];
        for i in 0..=raw.len() {
            assert_eq!(Options::parse(&raw[..i]).is_some(), matches!(i, 0 | 6 | 10));
        }
        assert_eq!(
            Options::parse(&raw).unwrap().first(5),
            Some([1, 2].as_slice())
        );
    }
    #[test]
    fn typed_prefix() {
        for n in 0..=128 {
            let p = Prefix::new(Ipv6Addr::from(u128::MAX), n).unwrap();
            assert_eq!(p.ip().to_bits().count_ones(), u32::from(n));
        }
        assert!(Prefix::new(Ipv6Addr::UNSPECIFIED, 129).is_none());
    }
}

#[cfg(test)]
mod grammar {
    use super::*;
    /// Seeded grammar fuzz on isolated TLV sequences. The expected cut
    /// positions are recorded during construction, independently of the
    /// parser. Not a corpus fed to an external process or network.
    #[test]
    fn option_boundaries_and_byte_roundtrip() {
        let mut seed = 0x5eed_2512_u32;
        let mut draw = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut bytes = Vec::new();
        let mut rebuilt = Vec::new();
        for _ in 0..1024 {
            bytes.clear();
            let mut boundaries = vec![0];
            for _ in 0..(1 + draw() % 12) {
                let code = draw() as u16;
                let len = (draw() % 32) as u16;
                bytes.extend_from_slice(&code.to_be_bytes());
                bytes.extend_from_slice(&len.to_be_bytes());
                bytes.extend((0..len).map(|_| draw() as u8));
                boundaries.push(bytes.len());
            }
            for end in 0..=bytes.len() {
                let options = Options::parse(&bytes[..end]);
                assert_eq!(options.is_some(), boundaries.contains(&end));
                if let Some(fields) = options {
                    rebuilt.clear();
                    for o in fields {
                        put(&mut rebuilt, o.code, o.data)
                    }
                    assert_eq!(rebuilt, bytes[..end]);
                }
            }
        }
    }
}
