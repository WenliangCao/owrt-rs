//! Validation shared by the server and the browser. These are LuCI form
//! rules (including the accepted port zero), not DNS resolver policy.
use std::net::Ipv6Addr;
#[path = "check/device.rs"]
pub mod device;
#[path = "check/dhcp.rs"]
pub mod dhcp;
#[path = "check/dns.rs"]
pub mod dns;
#[path = "check/fw.rs"]
pub mod fw;
#[path = "check/interfaces.rs"]
pub mod interfaces;
#[path = "check/ipset.rs"]
pub mod ipset;
#[path = "check/routing.rs"]
pub mod routing;
#[path = "check/switch.rs"]
pub mod switch;
#[path = "check/wireless.rs"]
pub mod wireless;

fn hostname(s: &str) -> bool {
    let a = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    if s.is_empty() || s.len() > 253 {
        return false;
    }
    if s.bytes().all(a) {
        return true;
    }
    let name = s.strip_suffix('.').unwrap_or(s);
    name.len() > 1
        && name.bytes().next().is_some_and(a)
        && name
            .bytes()
            .last()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && name.bytes().all(|b| a(b) || matches!(b, b'.' | b'-'))
        && name.bytes().any(|b| !b.is_ascii_digit() && b != b'.')
}

fn host(s: &str) -> bool {
    if hostname(s) || s.parse::<Ipv6Addr>().is_ok() {
        return true;
    }
    ipv4(s).is_some()
}

pub(super) fn ipv4(s: &str) -> Option<[u8; 4]> {
    let mut octets = [0; 4];
    let mut parts = s.split('.');
    for octet in &mut octets {
        let part = parts.next()?;
        if part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *octet = part.parse().ok()?;
    }
    parts.next().is_none().then_some(octets)
}

fn unsigned(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
        || s.strip_prefix('-')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b == b'0'))
}

pub fn invalid(name: &str, s: &str) -> Option<&'static str> {
    if s.is_empty() {
        return None;
    }
    match name {
        "hostname" if !hostname(s) => Some("valid hostname"),
        "log_ip" | "server" if !host(s) => Some("valid hostname or IP address"),
        "log_port" | "Port" if !unsigned(s) || s.parse::<i32>().map_or(true, |n| n > 65535) => {
            Some("valid port value")
        }
        "log_size" | "zram_size_mb" if !unsigned(s) => Some("positive integer value"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_and_hostname_are_not_interchangeable() {
        for name in ["_service", "A", "x-y.example.", "ab_c", "123"] {
            assert!(hostname(name), "{name}");
        }
        for address in ["2001:db8::1", "192.0.2.1", "192.000.002.001"] {
            assert!(!hostname(address));
            assert!(host(address));
        }
        for bad in [
            "bad host",
            "a-.",
            "10.14.100.256",
            "::ffff::1",
            "x/y",
            &"a".repeat(254),
        ] {
            assert!(!host(bad), "{bad}");
        }
    }
    #[test]
    fn form_numbers_do_not_use_the_rust_plus_sign_or_port_one_floor() {
        for good in ["", "0", "-0", "00053", "65535"] {
            assert_eq!(invalid("log_port", good), None);
        }
        for bad in ["-1", "65536", " 123", "+4", "2.1"] {
            assert!(invalid("log_port", bad).is_some());
        }
    }
}
