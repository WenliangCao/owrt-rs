//! LuCI's static lease and relay predicates. Use the live interface prefix,
//! not the dynamic start/limit range, when checking fixed addresses.
use super::{dns, ipv4, unsigned};

pub const RESERVED: [&str; 3] = ["known", "!known", "known-othernet"];

fn hex(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn mac(s: &str) -> bool {
    let mut parts = s.split(':');
    (0..6).all(|_| {
        parts
            .next()
            .is_some_and(|p| p == "*" || p.len() == 2 && hex(p))
    }) && parts.next().is_none()
}

fn duid(s: &str) -> Option<&'static str> {
    let mut fields = s.split('%');
    let duid = fields.next()?;
    let iaid = fields.next();
    if fields.next().is_some() {
        Some("maximum one \"%\"")
    } else if !(20..=260).contains(&duid.len()) || !duid.len().is_multiple_of(2) || !hex(duid) {
        Some("DUID with an even number (20 to 260) of hexadecimal characters")
    } else if iaid.is_some_and(|id| !(1..=8).contains(&id.len()) || !hex(id)) {
        Some("IAID of 1 to 8 hexadecimal characters")
    } else {
        None
    }
}

pub fn invalid(section: &str, key: &str, value: &str) -> Option<&'static str> {
    if value.is_empty() {
        return None;
    }
    match (section, key) {
        ("host", "name") if !dns::alias(value) => Some("valid hostname"),
        ("host", "ip") if value != "ignore" && ipv4(value).is_none() => Some("valid IPv4 address"),
        ("host", "mac") if !mac(value) => {
            Some("Expecting a valid MAC address, optionally including wildcards")
        }
        ("host", "duid") => duid(value),
        ("host", "hostid") if value.len() > 16 || !value.len().is_multiple_of(2) || !hex(value) => {
            Some("hexadecimal encoded value")
        }
        ("host", "tag") | ("match" | "vendorclass" | "userclass", "networkid")
            if RESERVED.contains(&value) =>
        {
            Some("Reserved tag")
        }
        ("dnsmasq", "dhcpleasemax") if !unsigned(value) => Some("positive integer value"),
        ("boot6", "arch") if !dns::in_range(value, 65535) => Some("value between 0 and 65535"),
        _ => None,
    }
}

pub fn relay(local: &str, server: &str) -> Option<&'static str> {
    if local.is_empty() || server.is_empty() {
        return Some("Both \"Relay from\" and \"Relay to address\" must be specified.");
    }
    let mut parts = server.split('#');
    let dest = parts.next()?;
    if let Some(port) = parts.next()
        && (parts.next().is_some() || !unsigned(port) || !matches!(port.parse::<u16>(), Ok(1..)))
    {
        return Some("Expected port number.");
    }
    if (ipv4(local).is_some() && ipv4(dest).is_some()) || (dns::v6(local) && dns::v6(dest)) {
        None
    } else {
        Some("Address families of \"Relay from\" and \"Relay to address\" must match.")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pool {
    network: u32,
    mask: u32,
}

impl Pool {
    pub fn new(addr: &str, prefix: u8) -> Option<Self> {
        let mask = !u32::MAX.checked_shr(u32::from(prefix)).unwrap_or(0);
        let network = u32::from_be_bytes(ipv4(addr)?) & mask;
        (prefix <= 32).then_some(Self { network, mask })
    }
    pub fn contains(self, ip: [u8; 4]) -> bool {
        u32::from_be_bytes(ip) & self.mask == self.network
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn static_pool_follows_network_not_dynamic_interval() {
        let pool = Pool::new("127.0.0.1", 8).unwrap();
        assert!(pool.contains([127, 0, 0, 31]));
        assert!(pool.contains([127, 1, 255, 10]));
        assert!(!pool.contains([128, 0, 0, 1]));
        assert!(
            Pool::new("192.0.2.1", 0)
                .unwrap()
                .contains([203, 0, 113, 5])
        );
        assert!(!Pool::new("192.0.2.1", 32).unwrap().contains([192, 0, 2, 2]));
        assert!(Pool::new("127.0.0.1", 33).is_none());
        assert!(Pool::new("::1", 8).is_none());
    }
    #[test]
    fn relay_is_a_pair() {
        assert_eq!(relay("127.0.0.1", "192.0.2.10#535"), None);
        assert_eq!(relay("::1", "2001:db8::5#65535"), None);
        for suffix in ["#0", "#65536", "#+53", "#53#4", "#53#"] {
            assert_eq!(
                relay("127.0.0.1", &format!("192.0.2.10{suffix}")),
                Some("Expected port number.")
            );
        }
        assert_eq!(relay("::1", "2001:db8::5"), None);
        assert!(relay("::1", "192.0.2.1").is_some());
        assert!(relay("", "192.0.2.1").is_some());
        assert!(relay("127.0.0.1", "192.0.2.1#").is_some());
    }
}
