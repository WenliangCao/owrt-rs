//! Offline-only constrained DHCP hook projection. There is deliberately no
//! publishing API, action executor, filesystem discovery or environment import.
//! A declined plan emits no rows, even for "bound" (withdraw then install).
#![forbid(unsafe_code)]

use owrt_ubus::blob::BlobBuf;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::net::{Ipv4Addr, Ipv6Addr};

const V4: &str = "ip mask subnet router dns domain lease serverid hostname ntpsrv timesrv message ZONE CUSTOMROUTES staticroutes msstaticroutes";
const V6: &str = "DYNAMIC PREFIXES ADDRESSES RA_ADDRESSES RA_ROUTES RDNSS RA_DNS DOMAINS RA_DOMAINS USERPREFIX NOSOURCEFILTER ZONE PASSTHRU";
const MAX_ROUTES: usize = 320; // room for two independent 128-entry v4 lists

type Env<'a> = BTreeMap<&'a str, &'a str>;

fn number(s: &str) -> Option<u32> {
    let n: u32 = s.parse().ok()?;
    (n <= i32::MAX as u32 && !s.starts_with('+') && (s == "0" || !s.starts_with('0'))).then_some(n)
}

fn cidr(value: &str, v6: bool) -> Option<(&str, &str)> {
    let (a, bits) = value.split_once('/')?;
    if v6 {
        a.parse::<Ipv6Addr>().ok()?;
    } else {
        a.parse::<Ipv4Addr>().ok()?;
    }
    (number(bits)? <= if v6 { 128 } else { 32 }).then_some((a, bits))
}

fn words<'a>(env: &Env<'a>, k: &str) -> impl Iterator<Item = &'a str> {
    env.get(k).copied().unwrap_or("").split_ascii_whitespace()
}

fn merge<'a>(e: &Env<'a>, dhcp: &str, ra: &str, addresses: bool) -> Vec<&'a str> {
    let key = |s: &'a str| {
        if addresses {
            s.split('/').next().unwrap_or("")
        } else {
            s
        }
    };
    let mut items: Vec<_> = words(e, dhcp).collect();
    let mut seen: BTreeSet<_> = items.iter().map(|&s| key(s)).collect();
    items.extend(words(e, ra).filter(|&s| seen.insert(key(s))));
    items
}

fn strings<'a>(b: &mut BlobBuf, name: &str, items: impl IntoIterator<Item = &'a str>) {
    let mut iter = items.into_iter().peekable();
    if iter.peek().is_none() {
        return;
    }
    let c = b.msg_open_array(name);
    for s in iter {
        b.msg_string("", s);
    }
    b.msg_close(c);
}

#[derive(Clone, Copy)]
struct Route<'a> {
    dst: (&'a str, &'a str),
    via: &'a str,
    src: &'a str,
    metric_valid: Option<(u32, u32)>,
}

fn emit<'a>(
    b: &mut BlobBuf,
    name: &str,
    routes: impl IntoIterator<Item = Route<'a>>,
) -> Option<()> {
    let mut routes = routes.into_iter().peekable();
    if routes.peek().is_none() {
        return Some(());
    }
    let outer = b.msg_open_array(name);
    for (i, r) in routes.enumerate() {
        if i >= MAX_ROUTES {
            return None;
        }
        let c = b.msg_open_table("");
        b.msg_string("target", r.dst.0)
            .msg_string("netmask", r.dst.1);
        if !r.via.is_empty() {
            b.msg_string("gateway", r.via);
        }
        if let Some((m, v)) = r.metric_valid {
            b.msg_u32("metric", m).msg_u32("valid", v);
        }
        if !r.src.is_empty() {
            b.msg_string("source", r.src);
        }
        b.msg_close(c);
    }
    b.msg_close(outer);
    Some(())
}

fn v4(b: &mut BlobBuf, e: &Env<'_>) -> Option<()> {
    let ip = *e.get("ip")?;
    let addr = ip.parse::<Ipv4Addr>().ok()?;
    let prefix = number(e.get("mask")?)?;
    let mask = u32::MAX
        .checked_shl(32u32.checked_sub(prefix)?)
        .unwrap_or(0);
    let subnet = e.get("subnet").copied().unwrap_or("255.255.255.0");
    subnet.parse::<Ipv4Addr>().ok()?;
    let arr = b.msg_open_array("ipaddr");
    let row = b.msg_open_table("");
    b.msg_string("ipaddr", ip).msg_string("mask", subnet);
    b.msg_close(row);
    b.msg_close(arr);
    let mut routes = Vec::new();
    let mut add = |dst, via| {
        if routes.len() >= MAX_ROUTES {
            return None;
        }
        routes.push(Route {
            dst,
            via,
            src: ip,
            metric_valid: None,
        });
        Some(())
    };
    for gw in words(e, "router") {
        let v = gw.parse::<Ipv4Addr>().ok()?;
        if (u32::from(addr) ^ u32::from(v)) & mask != 0 {
            add((gw, "32"), "")?;
        }
        add(("0.0.0.0", "0"), gw)?;
        for custom in words(e, "CUSTOMROUTES") {
            add(cidr(custom, false)?, gw)?;
        }
    }
    for key in ["staticroutes", "msstaticroutes"] {
        let mut pairs = words(e, key);
        for _ in 0..128 {
            let Some(dst) = pairs.next() else {
                break;
            };
            let gw = pairs.next()?;
            gw.parse::<Ipv4Addr>().ok()?;
            add(cidr(dst, false)?, gw)?;
        }
    }
    emit(b, "routes", routes)?;
    strings(b, "dns", words(e, "dns"));
    strings(b, "dns_search", words(e, "domain"));
    Some(())
}

fn lease(s: &str) -> Option<(&str, (&str, &str), u32, u32)> {
    let mut parts = s.split(',');
    let prefix = parts.next()?;
    let (a, m) = cidr(prefix, true)?;
    let preferred = number(parts.next()?)?;
    let valid = number(parts.next()?)?;
    parts
        .next()
        .is_none()
        .then_some((prefix, (a, m), preferred, valid))
}

fn v6(b: &mut BlobBuf, e: &Env<'_>, device: &str) -> Option<()> {
    let mut sources = Vec::new();
    let mut prefixes = Vec::new();
    let mut iaid = None;
    for p in words(e, "PREFIXES") {
        let (lease_text, published) = if let Some((head, class)) = p.split_once(",class=") {
            if class.len() != 8 || !class.bytes().all(|v| v.is_ascii_hexdigit()) {
                return None;
            }
            let key = iaid.get_or_insert_with(|| {
                let hash = owrt_ubus::digest::md5(device.as_bytes());
                format!(
                    "{:02x}{:02x}{:02x}{:02x}",
                    hash[0], hash[1], hash[2], hash[3]
                )
            });
            (head, if key == class { head } else { p })
        } else {
            (p, p)
        };
        prefixes.push(published);
        sources.push(lease(lease_text)?.0);
    }
    let addrs = merge(e, "ADDRESSES", "RA_ADDRESSES", true);
    if !addrs.is_empty() {
        let arr = b.msg_open_array("ip6addr");
        for s in addrs {
            let (src, (a, m), preferred, valid) = lease(s)?;
            sources.push(src);
            let row = b.msg_open_table("");
            b.msg_string("ipaddr", a)
                .msg_string("mask", m)
                .msg_u32("preferred", preferred)
                .msg_u32("valid", valid)
                .msg_bool("offlink", true);
            b.msg_close(row);
        }
        b.msg_close(arr);
    }
    // Lookup is textual: upstream does not canonicalize a prefix before
    // comparing it to a direct route. Preserve order and duplicate sources.
    let mut direct = BTreeSet::new();
    let mut rows = Vec::new();
    for s in words(e, "RA_ROUTES") {
        let mut parts = s.split(',');
        let dest = parts.next()?;
        let dst = cidr(dest, true)?;
        let via = parts.next()?;
        let valid = number(parts.next()?)?;
        let metric = number(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        if via.is_empty() {
            direct.insert(dst);
        } else {
            via.parse::<Ipv6Addr>().ok()?;
        }
        rows.push(Route {
            dst,
            via,
            src: "",
            metric_valid: Some((metric, valid)),
        });
    }
    // Stream source expansion into the bounded message. Never allocate
    // a second vector proportional to (gateways x delegated sources).
    let unfiltered = e.get("NOSOURCEFILTER") == Some(&"1");
    let output = rows.into_iter().flat_map(|r| {
        let origins: &[&str] = if unfiltered || direct.contains(&r.dst) {
            &[""]
        } else {
            &sources
        };
        origins.iter().map(move |src| Route { src, ..r })
    });
    emit(b, "routes6", output)?;
    strings(
        b,
        "ip6prefix",
        prefixes.into_iter().chain(words(e, "USERPREFIX")),
    );
    strings(b, "dns", merge(e, "RDNSS", "RA_DNS", false));
    strings(b, "dns_search", merge(e, "DOMAINS", "RA_DOMAINS", false));
    Some(())
}

fn plan(args: &[String]) -> Option<Vec<BlobBuf>> {
    let [family, event, device, interface, fields @ ..] = args else {
        return None;
    };
    if [device, interface].iter().any(|name| {
        name.is_empty()
            || name.len() > 63
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    }) {
        return None;
    }
    let allowed = match family.as_str() {
        "4" => V4,
        "6" => V6,
        _ => return None,
    };
    if fields.len() > 32 || fields.iter().map(|s| s.len()).sum::<usize>() > 16 * 1024 {
        return None;
    }
    let mut e = Env::new();
    for field in fields {
        let (k, v) = field.split_once('=')?;
        if !allowed.split_whitespace().any(|name| name == k)
            || !v
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_:, /=".contains(&c))
            || e.insert(k, v).is_some()
        {
            return None;
        }
    }
    let is6 = family == "6";
    if is6 && e.get("DYNAMIC") != Some(&"0") {
        return None;
    }
    let steps: &[bool] = match (is6, event.as_str()) {
        (true, "bound") => &[false, true],
        (true, "started" | "stopped" | "unbound") | (false, "deconfig") => &[false],
        (true, "ra-updated")
            if ["PREFIXES", "ADDRESSES", "RA_ADDRESSES", "USERPREFIX"]
                .iter()
                .all(|k| e.get(*k).is_none_or(|v| v.is_empty())) =>
        {
            &[]
        }
        (true, "informed" | "updated" | "rebound" | "ra-updated") | (false, "renew" | "bound") => {
            &[true]
        }
        _ => return None,
    };
    let mut plan = Vec::new();
    for &up in steps {
        let mut b = BlobBuf::new();
        b.msg_u32("action", 0).msg_bool("link-up", up);
        if up {
            let data = b.msg_open_table("data");
            for (env, key) in [
                ("PASSTHRU", "passthru"),
                ("ZONE", "zone"),
                ("ntpsrv", "ntpserver"),
                ("timesrv", "timeserver"),
                ("hostname", "hostname"),
                ("message", "message"),
                ("lease", "leasetime"),
                ("serverid", "dhcpserver"),
            ] {
                if let Some(value) = e.get(env).filter(|v| !v.is_empty()) {
                    if env == "lease" {
                        b.msg_u32(key, number(value)?);
                    } else {
                        b.msg_string(key, value);
                    }
                }
            }
            b.msg_close(data);
        }
        b.msg_bool("keep", false);
        if up {
            if is6 {
                v6(&mut b, &e, device)?;
            } else {
                v4(&mut b, &e)?;
            }
        }
        b.msg_string("interface", interface);
        if b.payload().len() > 64 * 1024 {
            return None;
        }
        plan.push(b);
    }
    Some(plan)
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let Some(messages) = plan(&args) else {
        std::process::exit(2)
    };
    let mut out = std::io::stdout().lock();
    for mut b in messages {
        out.write_all(b.as_bytes()).expect("write fixture");
    }
}
