//! Shared LuCI DNS validation. The address list and upstream syntax are
//! distinct from both the plain hostname widget and a socket address.
use super::{hostname, ipv4, unsigned};
use std::net::Ipv6Addr;

const NAME: &str = "valid hostname";
const ADDRESS: &str = "valid IP address";
const PORT: &str = "valid port value";

pub(super) fn alias(name: &str) -> bool {
    // The installed validator accepts an empty slot in a slash list.
    // Required individual values are checked by their owning control.
    if name.is_empty() {
        return true;
    }
    if name.len() > 256 {
        return false;
    }
    let name = name.strip_prefix('*').unwrap_or(name);
    let name = name.strip_prefix('.').unwrap_or(name);
    let name = name.strip_suffix('.').unwrap_or(name);
    name.split('.').all(|label| {
        let Some((&first, rest)) = label.as_bytes().split_first() else {
            return false;
        };
        label.len() <= 63
            && (first.is_ascii_alphanumeric() || first == b'_')
            && rest.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
            && !label.ends_with('-')
    })
}

fn domains(s: &str) -> bool {
    match s.strip_prefix('/').and_then(|v| v.strip_suffix('/')) {
        Some(names) => !names.is_empty() && names.split('/').all(alias),
        None => alias(s),
    }
}

fn endpoint(s: &str, adapter: char) -> Result<(&str, Option<&str>), &'static str> {
    let (name, port) = match s.split_once('#') {
        Some((a, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (a, Some(p)),
        Some(_) => return Err(ADDRESS),
        None => (s, None),
    };
    let address = match name.split_once(adapter) {
        Some((_, "")) => return Err(ADDRESS),
        Some((a, _)) => a,
        None => name,
    };
    if address.is_empty()
        || !address
            .bytes()
            .all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f'|b'.'|b':'))
    {
        return Err(ADDRESS);
    }
    Ok((address, port))
}

pub(super) fn v6(s: &str) -> bool {
    // LuCI accepts decimal zero padding in embedded IPv4 octets. A
    // leading or trailing :: also consumes one slot on the form.
    if let Some((head, last)) = s.rsplit_once(':')
        && last.contains('.')
    {
        let Some([a, b, c, d]) = ipv4(last) else {
            return false;
        };
        return v6(&format!(
            "{head}:{:x}:{:x}",
            u16::from_be_bytes([a, b]),
            u16::from_be_bytes([c, d])
        ));
    }
    if (s.starts_with("::") || s.ends_with("::"))
        && s.split(':').filter(|w| !w.is_empty()).count() >= 7
    {
        return false;
    }
    s.parse::<Ipv6Addr>().is_ok()
}

fn upstream(s: &str) -> Result<(), &'static str> {
    let address = if s.starts_with('/')
        && let Some((names, address)) = s.rsplit_once('/')
        && !names.is_empty()
    {
        if !matches!(names, "/" | "/#") && !names[1..].split('/').all(alias) {
            return Err(NAME);
        }
        address
    } else {
        s
    };
    if matches!(address, "" | "#") {
        return Ok(());
    }
    let (target, local) = address
        .split_once('@')
        .map_or((address, None), |(a, b)| (a, Some(b)));
    let (ip, port) = endpoint(target, '%')?;
    let source = local.map(|s| endpoint(s, '@')).transpose()?;
    if ipv4(ip).is_some() {
        if source.is_some_and(|(s, _)| ipv4(s).is_none()) {
            return Err("valid IPv4 address");
        }
    } else if v6(ip) {
        if source.is_some_and(|(s, _)| !v6(s)) {
            return Err("valid IPv6 address");
        }
    } else {
        return Err(ADDRESS);
    }
    if [port, source.and_then(|(_, p)| p)]
        .into_iter()
        .flatten()
        .any(|p| p.parse::<u16>().is_err())
    {
        return Err(PORT);
    }
    Ok(())
}

pub(super) fn in_range(s: &str, max: u16) -> bool {
    let raw = s.strip_prefix('-').unwrap_or(s);
    if !raw
        .split('.')
        .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    s.parse::<f64>()
        .is_ok_and(|n| (0.0..=f64::from(max)).contains(&n))
}

/// Empty/required and choice membership belong to the schema; here the
/// full row kind disambiguates e.g. a dnsmasq domain and an MX domain.
pub fn invalid(section: &str, key: &str, s: &str) -> Option<&'static str> {
    if s.is_empty() {
        return None;
    }
    match (section, key) {
        ("dnsmasq", "server") => upstream(s).err(),
        ("dnsmasq", "rebind_domain") if !domains(s) => Some(NAME),
        ("cname", "cname") if !alias(s) => Some(NAME),
        ("dnsmasq", "queryport" | "minport" | "maxport") | (_, "port") => super::invalid("Port", s),
        ("dnsmasq", "dnsforwardmax" | "ednspacket_max") | ("dnsrr", "rrnumber") if !unsigned(s) => {
            Some("positive integer value")
        }
        ("dnsmasq", "cachesize") if !in_range(s, 10000) => Some("value between 0 and 10000"),
        ("srvhost", "class" | "weight") | ("mxhost", "pref") if !in_range(s, u16::MAX) => {
            Some("value between 0 and 65535")
        }
        ("dnsrr", "_svc_priority") if !unsigned(s) || !in_range(s, u16::MAX) => {
            Some("value between 0 and 65535")
        }
        ("domain", "ip") if ipv4(s).is_none() && !v6(s) => Some(ADDRESS),
        ("domain", "name")
        | ("srvhost", "srv" | "target")
        | ("cname", "target")
        | ("mxhost", "domain" | "relay")
        | ("dnsrr", "rrname")
        | ("ipset", "domain")
            if !hostname(s) =>
        {
            Some(NAME)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dnsmasq_domains_are_not_plain_hostnames() {
        for s in [
            "/lan/*.test/",
            "/foo//bar/",
            "_srv.tld.",
            ".local",
            "*.example.test",
            "*foo",
        ] {
            assert!(domains(s), "{s}");
        }
        for s in ["/foo", "//", "*", "x_foo", "-example", "test-", "..test"] {
            assert!(!domains(s), "{s}");
        }
        assert!(super::hostname("x_foo"));
        assert!(!alias(&"a".repeat(64)));
        assert_eq!(invalid("dnsmasq", "domain", "*.test"), None);
        assert_eq!(invalid("mxhost", "domain", "*.test"), Some(NAME));
    }
    #[test]
    fn upstream_selection_and_bind_address_preserve_family() {
        for s in [
            "/#/",
            "//192.0.2.4#0",
            "/lan/*.test/#",
            "/foo.example/2001:db8::1%eth0#65535@::1@lo#53",
            "192.0.2.10@192.0.2.11#50",
            "::ffff:192.0.002.01",
        ] {
            assert_eq!(upstream(s), Ok(()), "{s}");
        }
        for (s, err) in [
            ("192.0.2.1#65536", PORT),
            ("::1#53@::2#70000", PORT),
            ("192.0.2.1@::1", "valid IPv4 address"),
            ("::1@192.0.2.1", "valid IPv6 address"),
            ("/bad-/::1", NAME),
            ("2001:DB8::1", ADDRESS),
            ("1.2.3.4@eth0", ADDRESS),
            ("::1%", ADDRESS),
            ("::1@", ADDRESS),
            ("10.1.1.1#-1", ADDRESS),
        ] {
            assert_eq!(upstream(s), Err(err), "{s}");
        }
    }
}
