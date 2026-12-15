//! Firewall fields shared by the CGI and Wasm form. Protocol labels are
//! the installed LuCI aliases, not the host's /etc/protocols.
use super::{
    routing::{address, port_range, prefix},
    unsigned,
};

const PROTOCOLS: &[(&str, u8, &str)] = &[
    ("ip", 0, "IP"),
    ("hopopt", 0, "HOPOPT"),
    ("icmp", 1, "ICMP"),
    ("igmp", 2, "IGMP"),
    ("ggp", 3, "GGP"),
    ("ipencap", 4, "IP-ENCAP"),
    ("st", 5, "ST"),
    ("tcp", 6, "TCP"),
    ("egp", 8, "EGP"),
    ("igp", 9, "IGP"),
    ("pup", 12, "PUP"),
    ("udp", 17, "UDP"),
    ("hmp", 20, "HMP"),
    ("xns-idp", 22, "XNS-IDP"),
    ("rdp", 27, "RDP"),
    ("iso-tp4", 29, "ISO-TP4"),
    ("dccp", 33, "DCCP"),
    ("xtp", 36, "XTP"),
    ("ddp", 37, "DDP"),
    ("idpr-cmtp", 38, "IDPR-CMTP"),
    ("ipv6", 41, "IPv6"),
    ("ipv6-route", 43, "IPv6-Route"),
    ("ipv6-frag", 44, "IPv6-Frag"),
    ("idrp", 45, "IDRP"),
    ("rsvp", 46, "RSVP"),
    ("gre", 47, "GRE"),
    ("esp", 50, "IPSEC-ESP"),
    ("ah", 51, "IPSEC-AH"),
    ("skip", 57, "SKIP"),
    ("icmpv6", 58, "IPv6-ICMP"),
    ("ipv6-icmp", 58, "IPv6-ICMP"),
    ("ipv6-nonxt", 59, "IPv6-NoNxt"),
    ("ipv6-opts", 60, "IPv6-Opts"),
    ("rspf", 73, "RSPF"),
    ("vmtp", 81, "VMTP"),
    ("eigrp", 88, "EIGRP"),
    ("ospf", 89, "OSPFIGP"),
    ("ax.25", 93, "AX.25"),
    ("ipip", 94, "IPIP"),
    ("etherip", 97, "ETHERIP"),
    ("encap", 98, "ENCAP"),
    ("pim", 103, "PIM"),
    ("ipcomp", 108, "IPCOMP"),
    ("vrrp", 112, "VRRP"),
    ("l2tp", 115, "L2TP"),
    ("isis", 124, "ISIS"),
    ("sctp", 132, "SCTP"),
    ("fc", 133, "FC"),
    ("mh", 135, "Mobility-Header"),
    ("ipv6-mh", 135, "Mobility-Header"),
    ("mobility-header", 135, "Mobility-Header"),
    ("udplite", 136, "UDPLite"),
    ("mpls-in-ip", 137, "MPLS-in-IP"),
    ("manet", 138, "MANET"),
    ("hip", 139, "HIP"),
    ("shim6", 140, "Shim6"),
    ("wesp", 141, "WESP"),
    ("rohc", 142, "ROHC"),
];

pub fn protocol(raw: &str) -> Option<(&str, &str)> {
    if raw == "all" {
        return Some(("all", "Any"));
    }
    let number = if let Some(h) = raw.strip_prefix("0x") {
        if h.is_empty() || h.len() > 2 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(u8::from_str_radix(h, 16).ok()?)
    } else if raw.len() <= 3 && raw.bytes().all(|b| b.is_ascii_digit()) {
        Some(raw.parse::<u8>().ok()?)
    } else {
        None
    };
    PROTOCOLS
        .iter()
        .find(|(name, n, _)| raw.eq_ignore_ascii_case(name) || Some(*n) == number)
        .map(|(name, _, label)| (*name, *label))
        .or_else(|| number.map(|_| (raw, raw)))
}

/// UI-only distinctions matter: both mark operations are stored as MARK,
/// but only one of the mutually exclusive payloads may survive a save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Accept,
    Drop,
    Reject,
    Notrack,
    Helper,
    Mark,
    Xor,
    Dscp,
}

impl Target {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "ACCEPT" => Self::Accept,
            "DROP" => Self::Drop,
            "REJECT" => Self::Reject,
            "NOTRACK" => Self::Notrack,
            "HELPER" => Self::Helper,
            "DSCP" => Self::Dscp,
            "MARK_SET" => Self::Mark,
            "MARK_XOR" => Self::Xor,
            _ => return None,
        })
    }
}

pub const CLASSES: &[&str] = &[
    "CS0", "CS1", "CS2", "CS3", "CS4", "CS5", "CS6", "CS7", "BE", "AF11", "AF12", "AF13", "AF21",
    "AF22", "AF23", "AF31", "AF32", "AF33", "AF41", "AF42", "AF43", "EF",
];
pub fn dscp(raw: &str) -> bool {
    if CLASSES.contains(&raw) {
        return true;
    }
    let (radix, digits) = raw.strip_prefix("0x").map_or((10, raw), |hex| (16, hex));
    (1..=2).contains(&digits.len())
        && digits.bytes().all(|n| n.is_ascii_hexdigit())
        && u8::from_str_radix(digits, radix).is_ok_and(|n| n <= 63)
}

fn interval(s: &str) -> bool {
    use std::net::IpAddr;
    let Some((a, b)) = positive(s).split_once('-') else {
        return false;
    };
    matches!((a.parse::<IpAddr>(),b.parse::<IpAddr>()),(Ok(lo),Ok(hi)) if lo.is_ipv4()==hi.is_ipv4()&&lo<=hi)
}

pub fn ip_error(s: &str) -> Option<&'static str> {
    (!s.is_empty() && !network(s) && !interval(s))
        .then_some("valid network in address/netmask notation")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy<'a> {
    Source(&'a str),
    Forward {
        reflection: bool,
        log: bool,
    },
    Traffic {
        target: Target,
        device: bool,
        log: bool,
    },
}

impl Policy<'_> {
    pub fn visible(self, key: &str, proto: &str, limit: &str) -> bool {
        if let Self::Traffic { target, device, .. } = self {
            match key {
                "device" => return device,
                "icmp_type" => {
                    return proto
                        .split_whitespace()
                        .any(|k| matches!(k, "icmp" | "icmpv6"));
                }
                "set_dscp" => return target == Target::Dscp,
                "set_helper" => return target == Target::Helper,
                "set_mark" => return target == Target::Mark,
                "set_xmark" => return target == Target::Xor,
                _ => (),
            }
        }
        match key {
            "src_port" | "dest_port" | "src_dport" | "snat_port" => ports(proto),
            "snat_ip" => self == Self::Source("SNAT"),
            "limit_burst" => !limit.is_empty(),
            "reflection_zone" | "reflection_src" => matches!(
                self,
                Self::Forward {
                    reflection: true,
                    ..
                }
            ),
            "log_limit" => matches!(
                self,
                Self::Forward { log: true, .. } | Self::Traffic { log: true, .. }
            ),
            _ => true,
        }
    }

    pub fn check(self, key: &str, s: &str) -> Option<Problem> {
        use Problem::{Expected, Message, Negated};
        if key == "src_mac" {
            return mac_error(s).map(|name| {
                if matches!(self, Self::Traffic { .. }) {
                    Expected(name)
                } else {
                    Negated(name)
                }
            });
        }
        match self {
            Self::Forward { .. } => match key {
                "src_dport" if s.is_empty() => return Some(Expected("non-empty value")),
                "dest_ip" if s.starts_with('!') || !s.is_empty() && !network(s) => {
                    return Some(Expected("valid network in address/netmask notation"));
                }
                "dest_port" => return invalid("snat_port", s),
                _ => (),
            },
            Self::Traffic { .. } => match key {
                "src_port" | "dest_port" => {
                    return s
                        .split_ascii_whitespace()
                        .find_map(|part| invalid(key, part));
                }
                "src_ip" | "dest_ip" => return ip_error(s).map(Negated),
                "device" if s.is_empty() => return Some(Expected("non-empty value")),
                "set_mark" | "set_xmark" if s.is_empty() => {
                    return Some(Message("Valid firewall mark required"));
                }
                "set_mark" | "set_xmark" if s != positive(s) || !mark(s) => {
                    return Some(Expected("valid firewall mark"));
                }
                "set_dscp" if s.is_empty() => return Some(Message("DSCP mark required")),
                "set_dscp" if !dscp(s) => return Some(Message("Invalid DSCP mark")),
                "dscp" if !s.is_empty() && !dscp(positive(s)) => {
                    return Some(Message("Invalid DSCP mark"));
                }
                _ => (),
            },
            Self::Source(_) => (),
        }
        invalid(key, s)
    }
}

pub fn rule_mac_error(s: &str) -> Option<&'static str> {
    s.split_ascii_whitespace()
        .any(|part| !super::ipset::mac(part))
        .then_some("valid MAC address")
}
pub fn mac_error(s: &str) -> Option<&'static str> {
    (!s.is_empty() && !super::ipset::mac(positive(s))).then_some("valid MAC address")
}
pub const FORWARD_MISMATCH: &str = "Address family, Internal IP address must match";
pub fn forward_address(family: &str, address: &str) -> Option<&'static str> {
    if address.is_empty() || family.is_empty() {
        return None;
    }
    let expected = if address.contains(':') {
        "ipv6"
    } else {
        "ipv4"
    };
    (family != expected).then_some(FORWARD_MISMATCH)
}

pub fn ports(proto: &str) -> bool {
    proto.split_whitespace().any(|k| matches!(k, "tcp" | "udp"))
}

fn date(s: &str) -> bool {
    let [yyyy, mm, dd] = parts(s, '-');
    if s.len() != 10 || yyyy.len() != 4 || mm.len() != 2 || dd.len() != 2 {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (yyyy.parse::<u16>(), mm.parse::<u8>(), dd.parse::<u8>()) else {
        return false;
    };
    y >= 2015
        && d >= 1
        && d <= match m {
            2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => 0,
        }
}

fn parts(s: &str, separator: char) -> [&str; 3] {
    let mut fields = s.split(separator);
    let parts = std::array::from_fn(|_| fields.next().unwrap_or_default());
    if fields.next().is_none() && parts.iter().all(|x| x.bytes().all(|b| b.is_ascii_digit())) {
        parts
    } else {
        [""; 3]
    }
}

fn time(s: &str) -> bool {
    let [h, m, ss] = parts(s, ':');
    s.len() == 8 && [h, m, ss].iter().all(|s| s.len() == 2) && h <= "23" && m <= "59" && ss <= "60"
}

pub fn positive(s: &str) -> &str {
    s.trim_start().strip_prefix('!').unwrap_or(s).trim_start()
}

pub fn word(s: &str) -> Option<u32> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (hex.len() <= 8 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| u32::from_str_radix(hex, 16).ok())
            .flatten()
    } else {
        (s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    }
}

fn mark(s: &str) -> bool {
    let raw = positive(s);
    let (n, mask) = raw.split_once('/').unwrap_or((raw, "0"));
    word(n).is_some() && word(mask).is_some()
}

pub fn limit(s: &str) -> Option<(u32, &'static str)> {
    let (amount, unit) = s.split_once('/')?;
    if unit.is_empty() {
        return None;
    }
    let name = ["second", "minute", "hour", "day"]
        .into_iter()
        .find(|name| name.starts_with(&unit.to_ascii_lowercase()))?;
    Some((word(amount)?, name))
}

fn network(s: &str) -> bool {
    let raw = positive(s);
    let v6 = raw.contains(':');
    let Some((addr, mask)) = raw.split_once('/') else {
        return address(raw, v6);
    };
    address(addr, v6) && (address(mask, v6) || prefix(mask.strip_prefix('-').unwrap_or(mask), v6))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Expected(&'static str),
    Negated(&'static str),
    Message(&'static str),
}

/// Zone identifiers are deliberately stricter than UCI section names.
/// The current fw4 form requires a non-digit and at least one more byte.
pub fn zone_problem(key: &str, raw: &str) -> Option<&'static str> {
    let uci = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    match key {
        "name" if raw.is_empty() => Some("non-empty value"),
        "name" if raw.len() < 2 || !uci(raw) || raw.as_bytes()[0].is_ascii_digit() => {
            Some("valid fw4 zone name UCI identifier")
        }
        "network" if !raw.is_empty() && !uci(raw) => Some("valid UCI identifier"),
        "subnet" if !raw.is_empty() => {
            let valid = positive(raw).split_once('/').is_some_and(|(ip, bits)| {
                let v6 = ip.contains(':');
                address(ip, v6) && prefix(bits.strip_prefix('-').unwrap_or(bits), v6)
            });
            (!valid).then_some("valid IPv4 or IPv6 CIDR")
        }
        "masq_src" | "masq_dest" => {
            let valid = raw.split_ascii_whitespace().all(|entry| {
                let s = positive(entry);
                uci(s) || super::hostname(s) || (!s.contains("/-") && network(s))
            });
            (!valid).then_some("One of the following: %s")
        }
        _ => None,
    }
}

#[cfg(test)]
mod zone_fields {
    use super::zone_problem;
    #[test]
    fn zone_name_and_covered_network_are_not_the_same_language() {
        for name in ["ab", "_1", "zone_with_long_name"] {
            assert_eq!(zone_problem("name", name), None)
        }
        for name in ["", "a", "4x", "test-name", "base.1", "☃️"] {
            assert!(zone_problem("name", name).is_some())
        }
        assert_eq!(zone_problem("network", "4"), None);
        assert!(zone_problem("network", "4.a").is_some());
    }
    #[test]
    fn subnets_require_a_prefix_but_masquerade_also_takes_names() {
        for s in ["192.0.2.0/-24", "!2001:db8::/32", "0.0.0.0/0"] {
            assert_eq!(zone_problem("subnet", s), None)
        }
        for s in ["192.0.2.0", "192.0.2.1/33", "::/129", "::/", "host"] {
            assert!(zone_problem("subnet", s).is_some())
        }
        assert_eq!(
            zone_problem("masq_dest", "lan !outside.example 192.0.2.1 2001:db8::/32"),
            None
        );
        assert!(zone_problem("masq_src", "example/128").is_some());
    }
}

fn invalid(key: &str, s: &str) -> Option<Problem> {
    use Problem::*;
    if s.is_empty() {
        return None;
    }
    Some(match key {
        "src_ip" | "dest_ip" | "src_dip" if !network(s) => {
            Negated("valid network in address/netmask notation")
        }
        "src_port" | "dest_port" | "src_dport" if !port_range(positive(s)) => {
            Negated("valid port or port range (port1-port2)")
        }
        "snat_ip" if !address(s, s.contains(':')) => Expected("valid IP address"),
        "snat_port" if !port_range(s) => Expected("valid port or port range (port1-port2)"),
        "limit_burst" if !unsigned(s) => Expected("positive integer value"),
        "limit" if limit(s).is_none() => Message("Invalid limit value"),
        "mark" if !mark(s) => Expected("valid firewall mark"),
        "start_time" | "stop_time" if !time(s) => Expected("valid time (HH:MM:SS)"),
        "start_date" | "stop_date" if !date(s) => Expected("valid date (YYYY-MM-DD)"),
        _ => return None,
    })
}

pub const MISMATCH: &str =
    "Address family, source address, destination address, rewrite IP address must match";
pub const REQUIRED: &str = "A rewrite IP must be specified!";

pub fn rewrite(
    family: &str,
    source: &str,
    dest: &str,
    ip: &str,
    required: bool,
) -> Option<&'static str> {
    if required && ip.is_empty() {
        return Some(REQUIRED);
    }
    let mut ipv6 = match family {
        "ipv4" => Some(false),
        "ipv6" => Some(true),
        _ => None,
    };
    for v in [source, dest, ip].into_iter().filter(|v| !v.is_empty()) {
        let six = v.contains(':');
        if ipv6.is_some_and(|expected| six != expected) {
            return Some(MISMATCH);
        }
        ipv6 = Some(six);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rule_options_distinguish_matches_from_assignments() {
        let mode = Policy::Traffic {
            target: Target::Mark,
            device: false,
            log: false,
        };
        for id in [
            "ACCEPT", "DROP", "REJECT", "NOTRACK", "MARK_SET", "MARK_XOR", "HELPER", "DSCP",
        ] {
            assert!(Target::parse(id).is_some());
        }
        assert_eq!(Target::parse("MARK"), None);
        for (k, v) in [
            ("src_port", "22 !53 8000-8050"),
            ("src_ip", "!192.0.2.1-192.0.2.10"),
            ("dest_ip", "2001:db8::1-2001:db8::3"),
            ("set_mark", "0x01/0x2"),
            ("dscp", "!EF"),
            ("set_dscp", "0x3f"),
        ] {
            assert_eq!(mode.check(k, v), None, "{k} {v}");
        }
        for (k, v) in [
            ("src_port", "80 90000"),
            ("dest_ip", "192.0.2.2-192.0.2.1"),
            ("src_ip", "192.0.2.2-::1"),
            ("set_mark", "!42"),
            ("set_xmark", ""),
            ("dscp", "!AF44"),
            ("set_dscp", "64"),
            ("set_dscp", "!EF"),
        ] {
            assert!(mode.check(k, v).is_some(), "{k} {v}");
        }
        for k in [
            "set_xmark",
            "set_helper",
            "set_dscp",
            "device",
            "log_limit",
            "dest_port",
            "limit_burst",
        ] {
            assert!(!mode.visible(k, "icmp", ""));
        }
        assert!(mode.visible("set_mark", "tcp", ""));
        assert!(mode.visible("icmp_type", "udp icmpv6", ""));
    }

    #[test]
    fn dates_and_negated_ranges() {
        for (k, v) in [
            ("start_time", "23:59:60"),
            ("stop_date", "2024-02-29"),
            ("start_date", "2400-02-29"),
            ("src_ip", "! 2001:db8::/-65"),
            ("dest_ip", "192.0.2.1/255.255.255.0"),
            ("src_port", "! 0-65535"),
            ("mark", "!0XFF/0xff"),
            ("limit", "0x40/min"),
        ] {
            assert_eq!(invalid(k, v), None, "{k} {v}");
        }
        for (k, v) in [
            ("stop_time", "24:00:00"),
            ("start_time", "0:59:60"),
            ("start_date", "2014-12-31"),
            ("start_date", "2100-02-29"),
            ("stop_date", "2024-01-00"),
            ("stop_date", "2024-02-28suffix"),
            ("snat_ip", "192.0.2.1/32"),
            ("dest_ip", "::1/129"),
            ("snat_port", "!1"),
            ("dest_port", "10-9"),
            ("mark", "4294967296"),
            ("limit", "40/notime"),
        ] {
            assert!(invalid(k, v).is_some(), "{k} {v}");
        }
    }
    #[test]
    fn forwarding_preserves_the_two_sides_of_the_mapping() {
        let d = Policy::Forward {
            reflection: false,
            log: true,
        };
        assert_eq!(d.check("src_dport", "!42-53"), None);
        assert!(d.check("src_dport", "").is_some());
        assert_eq!(d.check("src_dport", "-0"), None);
        assert!(d.check("dest_port", "!42-53").is_some());
        assert_eq!(d.check("src_dip", "!2001:db8::1/128"), None);
        assert!(d.check("dest_ip", "!192.0.2.1").is_some());
        assert_eq!(d.check("src_mac", "!02:00:00:00:00:11"), None);
        assert!(d.check("src_mac", "unknown").is_some());
        assert_eq!(forward_address("any", "192.0.2.1"), Some(FORWARD_MISMATCH));
        assert_eq!(forward_address("ipv4", "::1"), Some(FORWARD_MISMATCH));
        assert_eq!(forward_address("", "::1"), None);
        assert_eq!(forward_address("any", ""), None);
        assert!(d.visible("log_limit", "udp", ""));
        assert!(!d.visible("reflection_zone", "udp", ""));
        assert!(!d.visible("src_dport", "icmp", ""));
    }

    #[test]
    fn family_and_transport() {
        assert_eq!(
            rewrite("any", "!::1", "192.0.2.2", "", false),
            Some(MISMATCH)
        );
        assert_eq!(rewrite("ipv6", "", "", "", true), Some(REQUIRED));
        assert_eq!(rewrite("ipv4", "192.0.2.1", "", "", false), None);
        assert!(ports("icmp udp"));
        assert!(!ports("udplite"));
        assert_eq!(protocol("0x11"), Some(("udp", "UDP")));
        assert_eq!(protocol("58"), Some(("icmpv6", "IPv6-ICMP")));
        assert_eq!(protocol("255"), Some(("255", "255")));
        assert!(protocol("256").is_none());
        assert!(protocol("unknown").is_none());
    }
}
