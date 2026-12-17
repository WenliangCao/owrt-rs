//! The CGI and the editor use the same family, mask and port constraints.
//! Source addresses may contain a prefix, next hops may not, and route
//! destinations (including host routes) always have an explicit prefix.
use super::{ipv4, unsigned};
use std::net::Ipv6Addr;

pub(super) fn address(s: &str, v6: bool) -> bool {
    if v6 {
        s.parse::<Ipv6Addr>().is_ok()
    } else {
        ipv4(s).is_some()
    }
}

pub(super) fn prefix(s: &str, v6: bool) -> bool {
    s.len() <= if v6 { 3 } else { 2 }
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<u8>()
            .is_ok_and(|n| n <= if v6 { 128 } else { 32 })
}

pub(super) fn network(s: &str, v6: bool, source: bool) -> bool {
    match s.split_once('/') {
        Some((addr, mask)) => {
            address(addr, v6) && (prefix(mask, v6) || source && !v6 && ipv4(mask).is_some())
        }
        None => source && address(s, v6),
    }
}

pub(super) fn port_range(s: &str) -> bool {
    // A minus on zero is the sign of a single number, not a range.
    if unsigned(s) {
        return s.parse::<i32>().is_ok_and(|n| n <= 65535);
    }
    if let Some((a, b)) = s.split_once('-') {
        return a.bytes().chain(b.bytes()).all(|n| n.is_ascii_digit())
            && matches!((a.parse::<u16>(),b.parse::<u16>()),(Ok(low),Ok(high)) if low<=high);
    }
    false
}

pub fn limits(key: &str) -> Option<(i32, i32)> {
    match key {
        "mtu" => Some((64, 9000)),
        "ipproto" => Some((0, 255)),
        _ => None,
    }
}

/// Reject control characters before dispatch even on LuCI's free-form
/// table, mark and UID fields. They are UCI strings, not shell fragments.
pub fn invalid(key: &str, v6: bool, s: &str) -> Option<&'static str> {
    if s.is_empty() {
        return (key == "target").then_some("non-empty value");
    }
    if s.chars().any(char::is_control) {
        return Some("valid string");
    }
    match key {
        "target" | "src" | "dest" if !network(s, v6, false) => Some(if v6 {
            "valid IPv6 CIDR"
        } else {
            "valid IPv4 CIDR"
        }),
        "gateway" if !address(s, v6) => Some(if v6 {
            "valid IPv6 address"
        } else {
            "valid IPv4 address"
        }),
        "source" if !network(s, v6, true) => Some(if v6 {
            "valid IPv6 address or prefix"
        } else {
            "valid IPv4 address or network"
        }),
        "metric" | "mtu" | "priority" | "goto" | "tos" if !unsigned(s) => {
            Some("positive integer value")
        }
        k if limits(k).is_some_and(|(lo, hi)| {
            !unsigned(s) || !s.parse::<i32>().is_ok_and(|n| (lo..=hi).contains(&n))
        }) =>
        {
            Some("value between %f and %f")
        }
        "sport" | "dport" if !port_range(s) => Some("valid port or port range (port1-port2)"),
        "suppress_prefixlength"
            if !unsigned(s)
                || !s
                    .parse::<i32>()
                    .is_ok_and(|n| n <= if v6 { 128 } else { 32 }) =>
        {
            Some(if v6 {
                "valid IPv6 prefix value (0-128)"
            } else {
                "valid IPv4 prefix value (0-32)"
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn families_and_mask_rules_are_not_interchangeable() {
        for (v6, addr, other, width) in [
            (false, "192.000.002.001", "::1", 32),
            (true, "2001:db8::1", "0.0.0.0", 128),
        ] {
            for n in 0..=width + 1 {
                let cidr = format!("{addr}/{n}");
                for key in ["src", "dest", "target", "source"] {
                    assert_eq!(invalid(key, v6, &cidr).is_none(), n <= width);
                    assert!(invalid(key, v6, &format!("{other}/{n}")).is_some());
                }
                assert!(invalid("gateway", v6, &cidr).is_some());
                assert_eq!(
                    invalid("suppress_prefixlength", v6, &n.to_string()).is_none(),
                    n <= width
                );
            }
            assert!(invalid("target", v6, "").is_some());
            assert!(invalid("target", v6, addr).is_some());
            assert!(invalid("src", v6, "").is_none());
            assert!(invalid("gateway", v6, addr).is_none());
        }
        assert!(invalid("source", false, "192.0.2.9/255.255.255.0").is_none());
        assert!(invalid("src", false, "192.0.2.9/255.255.255.0").is_some());
    }
    #[test]
    fn ranges_do_not_grant_free_form_options() {
        for (k, a, b) in [
            ("sport", "0-65535", "65535-0"),
            ("dport", "0", "65536"),
            ("ipproto", "255", "256"),
            ("mtu", "64", "63"),
            ("mtu", "9000", "9001"),
            ("lookup", "custom", "wrong\nnext"),
            ("metric", "0", "+3"),
        ] {
            assert!(invalid(k, false, a).is_none());
            assert!(invalid(k, false, b).is_some());
        }
    }
}
