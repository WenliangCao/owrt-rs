//! odhcp6c: combine DHCP and router-advertisement state without losing
//! textual identity, original order, repeated sources or zero lifetimes.

use super::{
    dynamic::Candidates, integer, put_string, strings, up, Device, Effects, Env, Plan, Routes,
    MAX_BYTES,
};
use owrt_ubus::BlobBuf;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::net::Ipv6Addr;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Knob {
    HopLimit,
    Mtu,
    Reachable,
    Retransmit,
}

impl Knob {
    pub(super) fn path(self) -> (&'static str, &'static str) {
        match self {
            Self::HopLimit => ("conf", "hop_limit"),
            Self::Mtu => ("conf", "mtu"),
            Self::Reachable => ("neigh", "base_reachable_time_ms"),
            Self::Retransmit => ("neigh", "retrans_time_ms"),
        }
    }
}

pub(super) struct Nd<'a> {
    device: Device<'a>,
    hop: Option<u32>,
    mtu: Option<u32>,
    reachable: Option<u32>,
    retransmit: Option<u32>,
}

impl<'a> Nd<'a> {
    fn parse(env: &Env, device: Device<'a>) -> Option<Self> {
        // script.c:int_to_env uses a signed integer; negative/zero values
        // aren't writes. Absent hop_limit on the device is not a zero.
        let read = |key| match env.get(key) {
            "" => Some(None),
            n => match n.parse::<i64>().ok()? {
                ..=0 => Some(None),
                n => Some(Some(u32::try_from(n).ok()?)),
            },
        };
        Some(Self {
            device,
            hop: read("RA_HOPLIMIT")?,
            mtu: read("RA_MTU")?.filter(|m| *m >= 1280),
            reachable: read("RA_REACHABLE")?,
            retransmit: read("RA_RETRANSMIT")?,
        })
    }

    pub(super) fn apply(self, io: &mut impl Effects) {
        if let Some(hop) = self.hop {
            if io.hop_limit(self.device).is_some_and(|old| hop > old) {
                io.write(self.device, Knob::HopLimit, hop);
            }
        }
        for (knob, value) in [
            (Knob::Mtu, self.mtu),
            (Knob::Reachable, self.reachable),
            (Knob::Retransmit, self.retransmit),
        ] {
            if let Some(n) = value {
                io.write(self.device, knob, n);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Cidr<'a> {
    text: &'a str,
    addr: &'a str,
    bits: &'a str,
}

impl<'a> Cidr<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let (addr, bits) = text.split_once('/')?;
        addr.parse::<Ipv6Addr>().ok()?;
        if bits.starts_with('+') || (bits.len() > 1 && bits.starts_with('0')) {
            return None;
        }
        (bits.parse::<u8>().ok()? <= 128).then_some(Self { text, addr, bits })
    }
}

/// The producer retains T1/T2 in delegated prefix strings; address
/// publication uses only the first two lifetimes. Accept both the older
/// two-number fixtures and the current four-number rows.
struct Lease<'a> {
    cidr: Cidr<'a>,
    preferred: &'a str,
    valid: &'a str,
    preferred_s: u32,
    valid_s: u32,
}

impl<'a> Lease<'a> {
    fn parse(row: &'a str, delegated: bool) -> Option<Self> {
        let mut fields = row.split(',').peekable();
        let cidr = Cidr::parse(fields.next()?)?;
        let preferred = fields.next()?;
        let valid = fields.next()?;
        if fields.peek().is_some_and(|s| !s.contains('=')) {
            fields.next()?.parse::<u32>().ok()?;
            fields.next()?.parse::<u32>().ok()?;
        }
        if delegated {
            if let Some(iaid) = fields.peek().and_then(|s| s.strip_prefix("class=")) {
                if iaid.len() != 8 || !iaid.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return None;
                }
                fields.next();
            }
            if let Some(excluded) = fields.next() {
                Cidr::parse(excluded.strip_prefix("excluded=")?)?;
            }
        }
        fields.next().is_none().then_some(Self {
            cidr,
            preferred,
            valid,
            preferred_s: preferred.parse().ok()?,
            valid_s: valid.parse().ok()?,
        })
    }
}

fn publish_prefix<'a>(row: &'a str, device: Device<'_>, iaid: &mut Option<String>) -> Cow<'a, str> {
    if row.contains(",class=") {
        let tag = iaid.get_or_insert_with(|| {
            let hash = owrt_ubus::digest::md5(device.0.as_bytes());
            format!(
                ",class={:08x}",
                u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]])
            )
        });
        if row.contains(tag.as_str()) {
            return Cow::Owned(row.replacen(tag.as_str(), "", 1));
        }
    }
    Cow::Borrowed(row)
}

/// Preserve every DHCP entry, even repeats. RA entries are only appended
/// on the first new key. Equality is textual, not Ipv6Addr equality.
fn merge<'a>(env: &'a Env, dhcp: &str, ra: &str, addresses: bool) -> Option<Vec<&'a str>> {
    let key = |s: &'a str| {
        if addresses {
            s.split_once('/').map_or(s, |(addr, _)| addr)
        } else {
            s
        }
    };
    let mut list: Vec<_> = env.words(dhcp)?.collect();
    if !env.get(ra).is_empty() {
        let mut seen: BTreeSet<_> = list.iter().copied().map(key).collect();
        list.extend(env.words(ra)?.filter(|s| seen.insert(key(s))));
    }
    Some(list)
}

struct Route<'a> {
    dst: Cidr<'a>,
    via: &'a str,
    valid: u32,
    metric: u32,
}

impl<'a> Route<'a> {
    fn parse(row: &'a str) -> Option<Self> {
        let mut f = row.split(',');
        let dst = Cidr::parse(f.next()?)?;
        let via = f.next()?;
        if !via.is_empty() {
            via.parse::<Ipv6Addr>().ok()?;
        }
        let valid = f.next()?.parse().ok()?;
        let metric = f.next()?.parse().ok()?;
        f.next().is_none().then_some(Self {
            dst,
            via,
            valid,
            metric,
        })
    }

    fn fake(server: &'a str, valid: u32) -> Option<Self> {
        if !server.is_empty() {
            server.parse::<Ipv6Addr>().ok()?;
        }
        Some(Self {
            dst: Cidr::parse("::/0")?,
            via: server,
            valid,
            metric: 4096,
        })
    }

    fn extension_key(&self) -> Option<&'a str> {
        if self.via.is_empty() && self.dst.bits == "64" {
            // RFC 7278: shell pattern strips the shortest suffix *:: then
            // compares the literal text, NOT binary CIDR containment.
            Some(self.dst.addr.strip_suffix("::").unwrap_or(self.dst.addr))
        } else {
            None
        }
    }
}

/// A fake default is seeded by the first lease observed *while no routes
/// remain*. Extending address i can remove the last direct route, arming
/// address i+1. Keep ordered rows plus an index of the still-live keys.
struct Advertisements<'a> {
    rows: Vec<Route<'a>>,
    direct64: BTreeSet<&'a str>,
    pending_server: Option<&'a str>,
}

impl<'a> Advertisements<'a> {
    fn parse(env: &'a Env) -> Option<Self> {
        let mut rows = Vec::new();
        let mut direct64 = BTreeSet::new();
        let mut allow_fake = env.get("FAKE_ROUTES") == "1"
            && env.get("RA_ADDRESSES").is_empty()
            && env.get("RA_DNS").is_empty();
        for text in env.words("RA_ROUTES")? {
            let route = Route::parse(text)?;
            if let Some(key) = route.extension_key() {
                direct64.insert(key);
            } else {
                // A gateway or non-/64 survives every extension.
                allow_fake = false;
            }
            rows.push(route);
        }
        if rows.is_empty() && !env.get("RA_ROUTES").is_empty() {
            return None;
        }
        Some(Self {
            rows,
            direct64,
            pending_server: allow_fake.then(|| env.get("SERVER")),
        })
    }

    fn observe(&mut self, valid: u32) -> Option<()> {
        if self.direct64.is_empty() {
            if let Some(server) = self.pending_server.take() {
                self.rows.push(Route::fake(server, valid)?);
            }
        }
        Some(())
    }

    fn extend(&mut self, addr: &str) {
        // Each validated IPv6 address has a bounded number of ASCII prefixes.
        // Consume matching keys once; no repeated scans of the route list.
        for n in 0..=addr.len() {
            if self.direct64.is_empty() {
                break;
            }
            self.direct64.remove(&addr[..n]);
        }
    }

    fn publish(self, env: &Env, mut output: Routes<'_>, sources: &[&str]) -> Option<()> {
        let Self {
            mut rows, direct64, ..
        } = self;
        rows.retain(|route| {
            route
                .extension_key()
                .is_none_or(|key| direct64.contains(key))
        });
        let unfiltered = env.get("NOSOURCEFILTER") == "1";
        let direct: BTreeSet<_> = rows
            .iter()
            .filter(|r| r.via.is_empty())
            .map(|r| r.dst.text)
            .collect();
        for route in rows {
            let dst = (route.dst.addr, route.dst.bits);
            let attrs = Some((route.metric, route.valid));
            if unfiltered || route.via.is_empty() || direct.contains(route.dst.text) {
                output.add(dst, route.via, "", attrs)?;
            } else {
                // No sources means no such route. USERPREFIX and the generated
                // RFC 7278 prefixes are not in the source list.
                for source in sources {
                    output.add(dst, route.via, source, attrs)?;
                }
            }
        }
        output.finish();
        Some(())
    }
}

fn add_address(b: &mut BlobBuf, lease: &Lease<'_>) {
    let row = b.msg_open_table("");
    b.msg_string("ipaddr", lease.cidr.addr)
        .msg_string("mask", lease.cidr.bits);
    integer(b, "preferred", lease.preferred_s.into());
    integer(b, "valid", lease.valid_s.into());
    b.msg_bool("offlink", true);
    b.msg_close(row);
}

pub(super) fn setup<'a>(
    env: &'a Env,
    interface: &'a str,
    device: Device<'a>,
    bound: bool,
) -> Option<Plan<'a>> {
    let mut link = up(|b| {
        put_string(b, "passthru", env.get("PASSTHRU"));
        put_string(b, "zone", env.get("ZONE"));
        Some(())
    })?;
    let mut routes = Advertisements::parse(env)?;
    let mut sources = Vec::new();
    let mut prefixes = Vec::new();
    let mut iaid = None;
    for row in env.words("PREFIXES")? {
        let lease = Lease::parse(row, true)?;
        routes.observe(lease.valid_s)?;
        sources.push(lease.cidr.text);
        prefixes.push(publish_prefix(row, device, &mut iaid));
    }
    let pd_count = sources.len();
    prefixes.extend(env.words("USERPREFIX")?.map(Cow::Borrowed));
    let addresses = merge(env, "ADDRESSES", "RA_ADDRESSES", true)?;
    if !addresses.is_empty() {
        let array = link.msg_open_array("ip6addr");
        for row in addresses {
            let lease = Lease::parse(row, false)?;
            routes.observe(lease.valid_s)?;
            sources.push(lease.cidr.text);
            add_address(&mut link, &lease);
            if lease.cidr.bits == "64"
                && env.get("PREFIXES").is_empty()
                && !env.get("EXTENDPREFIX").is_empty()
            {
                routes.extend(lease.cidr.addr);
                prefixes.push(Cow::Owned(format!(
                    "{},{},{}",
                    lease.cidr.text, lease.preferred, lease.valid
                )));
            }
        }
        link.msg_close(array);
    }
    routes.publish(env, Routes::new(&mut link, "routes6"), &sources)?;
    strings(&mut link, "ip6prefix", prefixes.iter().map(|p| p.as_ref()));
    strings(&mut link, "dns", merge(env, "RDNSS", "RA_DNS", false)?);
    strings(
        &mut link,
        "dns_search",
        merge(env, "DOMAINS", "RA_DOMAINS", false)?,
    );
    link.msg_string("interface", interface);
    if link.payload().len() > MAX_BYTES {
        return None;
    }
    let dynamic = if env.get("DYNAMIC") == "0" {
        None
    } else {
        Some(Candidates::parse(env, interface, sources, pd_count)?)
    };
    Some(Plan::V6 {
        withdraw: bound.then(|| super::down(interface)),
        nd: Nd::parse(env, device)?,
        link,
        dynamic,
    })
}
