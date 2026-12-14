//! Value predicates; no configuration reads, filesystem access or shell.
use super::{parser::space, Arguments, Kind};
use owrt_platform::text::float_prefix;
use std::net::IpAddr;

#[derive(Clone, Copy)]
pub(super) enum Family {
    V4,
    V6,
    Either,
}

#[derive(Clone, Copy)]
pub(super) enum Scalar {
    Min,
    Max,
    Range,
    MinLength,
    MaxLength,
    RangeLength,
    Integer,
    Unsigned,
    Float,
    UnsignedFloat,
    Boolean,
    String,
    Hex,
    Address(Family),
    Cidr(Family),
    Netmask4,
    Netmask6,
    IpMask(Family),
    Port,
    PortRange,
    Mac,
    UciName,
    WpaKey,
    WepKey,
    Hostname,
    Host,
    Network,
    Phone,
}

const FALSE: [&[u8]; 5] = [b"0", b"off", b"false", b"no", b"disabled"];
const TRUE: [&[u8]; 5] = [b"1", b"on", b"true", b"yes", b"enabled"];

/// The upstream validator folds case but the shell converter does not.
pub(super) fn boolean_output(value: &[u8]) -> &'static [u8] {
    if TRUE.contains(&value) {
        b"1"
    } else if FALSE.contains(&value) {
        b"0"
    } else {
        b""
    }
}

pub(super) fn float(value: &[u8]) -> Option<f64> {
    let (n, used) = float_prefix(value)?;
    (used == value.len()).then_some(n)
}

// Operands in the published LP64 ABI use base-0 C integer syntax, saturate
// at long/unsigned long before narrowing to int and do not test errno.
// Keep an overflow marker, since unsigned negation applies only on success.
struct IntegerPrefix<'a> {
    negative: bool,
    magnitude: Option<u64>,
    rest: &'a [u8],
}

impl IntegerPrefix<'_> {
    fn unsigned(&self) -> u64 {
        match self.magnitude {
            Some(m) if self.negative => m.wrapping_neg(),
            Some(m) => m,
            None => u64::MAX,
        }
    }

    fn signed(&self) -> i32 {
        let n = self.magnitude.unwrap_or(u64::MAX);
        let long = if self.negative {
            -(i128::from(n)).min(1 << 63)
        } else {
            i128::from(n.min(i64::MAX as u64))
        };
        long as i32
    }
}

fn integer(input: &[u8], mut base: i32) -> Option<IntegerPrefix<'_>> {
    if base != 0 && !(2..=36).contains(&base) {
        return None;
    }
    let input = &input[input.iter().take_while(|&&b| space(b)).count()..];
    let (negative, mut digits) = match input {
        [b'-', tail @ ..] => (true, tail),
        [b'+', tail @ ..] => (false, tail),
        _ => (false, input),
    };
    if matches!(base, 0 | 16)
        && matches!(digits, [b'0', b'x' | b'X', d, ..] if d.is_ascii_hexdigit())
    {
        base = 16;
        digits = &digits[2..];
    } else if base == 0 {
        base = if digits.starts_with(b"0") { 8 } else { 10 };
    }
    let mut magnitude = Some(0u64);
    let mut used = 0;
    for &byte in digits {
        let Some(d) = char::from(byte).to_digit(base as u32) else {
            break;
        };
        magnitude = magnitude.and_then(|m| m.checked_mul(base as u64)?.checked_add(u64::from(d)));
        used += 1;
    }
    (used != 0).then_some(IntegerPrefix {
        negative,
        magnitude,
        rest: &digits[used..],
    })
}

// CIDR suffixes and second range endpoints check *end only; an empty
// suffix therefore behaves as zero. A standalone port still needs digits.
fn endpoint(s: &[u8]) -> Option<i32> {
    if s.is_empty() {
        return Some(0);
    }
    let n = integer(s, 10)?;
    n.rest.is_empty().then_some(n.unsigned() as i32)
}

fn port(s: &[u8], range: bool) -> bool {
    let Some(n) = integer(s, 10) else {
        return false;
    };
    let lo = n.unsigned() as i32;
    if lo > 65535 {
        return false;
    }
    match n.rest {
        [] => true,
        [b'-', rest @ ..] if range => endpoint(rest).is_some_and(|hi| (lo..=65535).contains(&hi)),
        _ => false,
    }
}

// musl ether_aton accepts six complete strtoul(base=16) fields, not just
// six pairs of digits. In particular extra leading zeros are significant
// for consumption but not for range. Unlike libc, retain no static buffer.
fn mac(s: &[u8]) -> bool {
    let mut fields = s.split(|&b| b == b':');
    (0..6).all(|_| {
        fields.next().is_some_and(|field| {
            field.is_empty()
                || integer(field, 16).is_some_and(|n| n.rest.is_empty() && n.unsigned() <= 255)
        })
    }) && fields.next().is_none()
}

fn address(s: &[u8], family: Family) -> Option<IpAddr> {
    let ip: IpAddr = std::str::from_utf8(s).ok()?.parse().ok()?;
    match (family, ip) {
        (Family::V4, IpAddr::V6(_)) | (Family::V6, IpAddr::V4(_)) => None,
        _ => Some(ip),
    }
}

fn netmask(s: &[u8], family: Family) -> bool {
    match address(s, family) {
        Some(IpAddr::V4(ip)) => {
            let bits = u32::from(ip);
            bits.leading_ones() + bits.trailing_zeros() == 32
        }
        // The released predicate accepts only whole-byte IPv6 masks.
        Some(IpAddr::V6(ip)) => ip
            .octets()
            .into_iter()
            .skip_while(|&b| b == 255)
            .all(|b| b == 0),
        None => false,
    }
}

fn network(s: &[u8], family: Family, cidr: bool) -> bool {
    let mut parts = s.splitn(2, |&b| b == b'/');
    let Some(ip) = parts.next().and_then(|v| address(v, family)) else {
        return false;
    };
    let Some(suffix) = parts.next() else {
        return true;
    };
    // Match the exact admitted input lengths, including the extra NUL
    // in the upstream buffer declarations. No copying or truncation.
    let (width, bits, family) = match ip {
        IpAddr::V4(_) => (15, 32, Family::V4),
        IpAddr::V6(_) => (45, 128, Family::V6),
    };
    if cidr {
        let decimals = if bits == 32 { 2 } else { 3 };
        s.len() <= width + 1 + decimals + 1 && endpoint(suffix).is_some_and(|n| n <= bits)
    } else {
        s.len() <= width * 2 + 2 && netmask(suffix, family)
    }
}

fn hostname(value: &[u8]) -> bool {
    let mut labels = value.rsplit(|&b| b == b'.');
    let Some(last) = labels.next() else {
        return false;
    };
    (1..=255).contains(&last.len())
        && labels.all(|s| (1..=63).contains(&s.len()))
        && value
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn uciname(value: &[u8]) -> bool {
    value
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'_')
}

impl Scalar {
    pub(super) fn check(self, v: &[u8], args: Arguments<'_, '_>) -> Option<Kind> {
        use Scalar::*;
        let signed = || {
            integer(v, 0)
                .filter(|n| n.rest.is_empty())
                .map(|n| n.signed())
        };
        let len = v.len() as i32;
        let output = match self {
            Min | Max | Range | Integer | Unsigned | Float | UnsignedFloat | Port => Kind::Number,
            Boolean => Kind::Bool,
            _ => Kind::String,
        };
        let matches = match self {
            Min => signed()? >= args.number(0)?,
            Max => signed()? <= args.number(0)?,
            Range => (args.number(0)?..=args.number(1)?).contains(&signed()?),
            MinLength => v.len() >= args.number(0)? as usize,
            MaxLength => v.len() <= args.number(0)? as usize,
            RangeLength => (args.number(0)?..=args.number(1)?).contains(&len),
            Integer | Unsigned => {
                let first = *v.first()?;
                (first.is_ascii_hexdigit() || (matches!(self, Integer) && first == b'-'))
                    && integer(v, args.number(0).unwrap_or_default())
                        .is_some_and(|n| n.rest.is_empty())
            }
            Float => float(v).is_some(),
            UnsignedFloat => float(v)? as i32 >= 0,
            Boolean => FALSE
                .into_iter()
                .chain(TRUE)
                .any(|s| v.eq_ignore_ascii_case(s)),
            String | Hex => {
                args.number(0).is_none_or(|min| len >= min)
                    && args.number(1).is_none_or(|max| len <= max)
                    && (matches!(self, String)
                        || (v.len().is_multiple_of(2) && v.iter().all(u8::is_ascii_hexdigit)))
            }
            Address(family) => address(v, family).is_some(),
            Cidr(family) => network(v, family, true),
            Netmask4 => netmask(v, Family::V4),
            Netmask6 => netmask(v, Family::V6),
            IpMask(family) => network(v, family, false),
            Port => port(v, false),
            PortRange => port(v, true),
            Mac => mac(v),
            UciName => uciname(v),
            WpaKey => {
                (8..=63).contains(&v.len())
                    || (v.len() == 64 && v.iter().all(u8::is_ascii_hexdigit))
            }
            WepKey => {
                let key = v.strip_prefix(b"s:").unwrap_or(v);
                matches!(key.len(), 5 | 13)
                    || (matches!(key.len(), 10 | 26) && key.iter().all(u8::is_ascii_hexdigit))
            }
            Hostname => hostname(v),
            Host => hostname(v) || address(v, Family::Either).is_some(),
            Network => uciname(v) || hostname(v) || address(v, Family::Either).is_some(),
            Phone => v
                .iter()
                .all(|b| b.is_ascii_digit() || matches!(b, b'*' | b'#' | b'!' | b'.')),
        };
        matches.then_some(output)
    }
}
