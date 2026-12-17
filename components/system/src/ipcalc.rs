//! IPv4 subnet and DHCP range calculation for the ipcalc.sh calling convention.

use std::io::{self, Write};
use std::net::Ipv4Addr;

#[derive(Clone, Copy)]
enum Format {
    Dotted,
    Decimal,
    Hex,
}

impl Format {
    fn address(self, value: u32) -> String {
        match self {
            Self::Dotted => Ipv4Addr::from(value).to_string(),
            Self::Decimal => value.to_string(),
            Self::Hex => format!("{value:x}"),
        }
    }
}

struct Subnet {
    ip: u32,
    netmask: u32,
}

#[derive(Debug)]
struct Invalid {
    code: u8,
    message: String,
}

fn error(message: String) -> Invalid {
    Invalid { code: 1, message }
}

fn usage() -> Invalid {
    error("Usage: ipcalc.sh [ -d | -x ] address/prefix [ start limit ]".into())
}

fn decimal(s: &str) -> Result<u32, Invalid> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        // The extra space is observable in ipv4.sh's diagnostic.
        return Err(error(format!("Not a decimal integer ({s} )")));
    }
    let n = s
        .parse()
        .map_err(|_| error(format!("Out of range ({s})")))?;
    if s.len() > 1 && s.starts_with('0') {
        // BusyBox ash treats a leading zero as octal before comparing
        // normalised notation. Invalid octal aborts the caller with status 2.
        if s.contains(['8', '9']) {
            return Err(Invalid {
                code: 2,
                message: "/bin/ipcalc.sh: line 36: arithmetic syntax error".into(),
            });
        }
        return Err(error(format!("Not normalized notation ({s})")));
    }
    Ok(n)
}

fn dotted(s: &str) -> Result<u32, Invalid> {
    s.parse::<Ipv4Addr>()
        .map(u32::from)
        .map_err(|_| error(format!("Not a dotted quad ({s})")))
}

fn mask(s: &str) -> Result<u32, Invalid> {
    let m = dotted(s)?;
    if m.leading_ones() != m.count_ones() {
        return Err(error(format!("Not a contiguous netmask ({m:08x})")));
    }
    Ok(m)
}

impl Subnet {
    fn parse<'a>(args: &'a [&'a str]) -> Result<(Self, &'a [&'a str]), Invalid> {
        let (&first, rest) = args.split_first().ok_or_else(usage)?;
        let (ip, netmask, rest) = if let Some((addr, suffix)) = first.rsplit_once('/') {
            let ip = dotted(addr)?;
            let m = if suffix.contains('.') {
                mask(suffix)?
            } else {
                let prefix = decimal(suffix)?;
                if prefix > 32 {
                    return Err(error(format!("Prefix out of range ({prefix})")));
                }
                !u32::MAX.checked_shr(prefix).unwrap_or(0)
            };
            (ip, m, rest)
        } else {
            let ip = dotted(first)?;
            let (&m, tail) = rest
                .split_first()
                .ok_or_else(|| error("Not a dotted quad ()".into()))?;
            (ip, mask(m)?, tail)
        };
        if !matches!(rest.len(), 0 | 2) {
            return Err(usage());
        }
        Ok((Self { ip, netmask }, rest))
    }

    fn network(&self) -> u32 {
        self.ip & self.netmask
    }

    fn broadcast(&self) -> u32 {
        self.ip | !self.netmask
    }

    fn has_broadcast(&self) -> bool {
        !self.netmask >= 3
    }

    fn range(&self, offset: u32, length: u32) -> Option<(u32, u32)> {
        // /31 permits both endpoints. /32 still cannot lease the router
        // address. Keep the extra bit for a full /0 and start past u32::MAX.
        let network = self.network();
        let lower = network + u32::from(self.has_broadcast());
        let upper = self.broadcast() - u32::from(self.has_broadcast());
        let start = (network | (offset & !self.netmask)).max(lower);
        let start = if start == self.ip {
            start.checked_add(1)?
        } else {
            start
        };
        let end = start.saturating_add(length.checked_sub(1)?).min(upper);
        let end = if end == self.ip {
            end.checked_sub(1)?
        } else {
            end
        };
        (start <= end).then_some((start, end))
    }
}

pub(super) fn run(args: &[&str], out: &mut impl Write, err: &mut impl Write) -> io::Result<u8> {
    let (fmt, args) = match args {
        ["-d", rest @ ..] => (Format::Decimal, rest),
        ["-x", rest @ ..] => (Format::Hex, rest),
        _ => (Format::Dotted, args),
    };
    let report = |e: Invalid, err: &mut dyn Write| {
        writeln!(err, "{}", e.message)?;
        Ok(e.code)
    };
    let (net, rest) = match Subnet::parse(args) {
        Ok(v) => v,
        Err(e) => return report(e, err),
    };
    let ip = fmt.address(net.ip);
    let network = fmt.address(net.network());
    let prefix = net.netmask.leading_ones();
    writeln!(out, "IP={ip}\nNETMASK={}", fmt.address(net.netmask))?;
    if net.has_broadcast() {
        writeln!(out, "BROADCAST={}", fmt.address(net.broadcast()))?;
    }
    writeln!(
        out,
        "NETWORK={network}\nPREFIX={prefix}\nCOUNT={}",
        u64::from(!net.netmask) + 1
    )?;
    let [start, limit] = rest else { return Ok(0) };
    if start.is_empty() && limit.is_empty() {
        return Ok(0);
    }
    // Callers consume the base address even on a failed range request.
    out.flush()?;
    let range = decimal(start).and_then(|s| decimal(limit).map(|n| net.range(s, n)));
    let (start, end) = match range {
        Err(e) => return report(e, err),
        Ok(None) => {
            return report(
                error(format!("network ({network}/{prefix}) too small")),
                err,
            );
        }
        Ok(Some(pair)) => pair,
    };
    let inside = (start..=end).contains(&net.ip);
    let (start, end) = (fmt.address(start), fmt.address(end));
    if inside {
        writeln!(err, "warning: address {ip} inside range {start}..{end}")?;
    }
    writeln!(out, "START={start}\nEND={end}")?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_ranges_are_ordered_confined_and_do_not_lease_router_endpoints() {
        for prefix in 24..=32 {
            let mask = u32::MAX << (32 - prefix);
            for ip in [0, 1, 2, 127, 254, 255, u32::MAX - 1, u32::MAX] {
                let net = Subnet { ip, netmask: mask };
                for n in [0, 1, 2, 32, 127, 255, 256, u32::MAX] {
                    for length in [0, 1, 2, 64, 255, u32::MAX] {
                        if let Some((a, b)) = net.range(n, length) {
                            assert!(a <= b && b - a < length);
                            assert_eq!((a & mask, b & mask), (ip & mask, ip & mask));
                            assert!(![a, b].contains(&ip));
                            if prefix <= 30 {
                                assert!(a > net.network() && b < net.broadcast());
                            }
                        }
                    }
                }
            }
        }
    }
}
