//! An existing scalar and a CIDR list are distinct UCI representations.
//! The preview follows the first effective subnet. Switching the editor to
//! CIDR must not lose bits of an irregular but syntactically valid mask.
use super::ipv4;
use std::net::Ipv4Addr;

fn dotted(s: &str) -> bool {
    let mut parts = s.split('.');
    (0..4).all(|_| {
        parts
            .next()
            .is_some_and(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
    }) && parts.next().is_none()
}

pub fn list_address(s: &str) -> bool {
    s.split_once('/').is_some_and(|(ip, mask)| {
        dotted(ip)
            && (dotted(mask)
                || (1..=2).contains(&mask.len()) && mask.bytes().all(|b| b.is_ascii_digit()))
    })
}

pub fn prefix(mask: &str) -> Option<u8> {
    let word = u32::from_be_bytes(ipv4(mask)?);
    let n = word.leading_ones() as u8;
    (word == bits(n)).then_some(n)
}

fn bits(n: u8) -> u32 {
    !u32::MAX.checked_shr(u32::from(n)).unwrap_or_default()
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct V4Hint {
    pub mask: Option<String>,
    pub broadcast: Option<Ipv4Addr>,
}

pub fn subnet(ips: &[&str], mask: &str) -> V4Hint {
    let first = if mask.is_empty() {
        ips.iter().copied().find(|ip| ip.contains('/'))
    } else {
        ips.first().copied()
    };
    let addr = first.unwrap_or_default();
    let (ip, raw) = match addr.split_once('/') {
        Some((ip, raw)) => (ip, raw.split('/').next().unwrap_or_default()),
        None if !mask.is_empty() => (addr, mask),
        None => return V4Hint::default(),
    };
    let normalized = if raw.bytes().all(|b| b.is_ascii_digit()) {
        let prefix = if raw.is_empty() {
            0
        } else if let Ok(n @ 0..=32) = raw.parse::<u8>() {
            n
        } else {
            return V4Hint::default();
        };
        Ipv4Addr::from(bits(prefix)).to_string()
    } else if raw
        .split_once('.')
        .is_some_and(|(a, b)| a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()))
    {
        // No rounded fractional prefix.
        return V4Hint::default();
    } else {
        raw.to_owned()
    };
    let broadcast = ipv4(ip)
        .zip(ipv4(&normalized))
        .map(|(ip, m)| Ipv4Addr::from(u32::from_be_bytes(ip) | !u32::from_be_bytes(m)));
    V4Hint {
        mask: Some(normalized),
        broadcast,
    }
}

pub fn global_problem(key: &str, value: &str) -> Option<&'static str> {
    match key {
        "ula_prefix" => (!value.is_empty() && !super::routing::network(value, true, false))
            .then_some("valid IPv6 CIDR"),
        "dhcp_default_duid" => (!value.is_empty()
            && (!(6..=260).contains(&value.len())
                || !value.len().is_multiple_of(2)
                || !value.bytes().all(|b| b.is_ascii_hexdigit())))
        .then_some("hexadecimal key"),
        "multipath" | "tcp_l3mdev" | "udp_l3mdev" => {
            (!matches!(value, "0" | "1")).then_some("valid flag")
        }
        "packet_steering" => (!matches!(value, "" | "0" | "1" | "2")).then_some("valid value"),
        "steering_flows" => (!super::unsigned(value)).then_some("positive integer value"),
        _ => Some("valid option"),
    }
}

// Apply the dependency graph on both sides of the request. A hidden
// option is not interchangeable with a submitted empty string.
pub fn active<'a>(original: &str, key: &str, get: impl Fn(&str) -> Option<&'a str>) -> bool {
    let selected = get("proto").unwrap_or(original);
    match key {
        "name" | "_ifacestat_modal" | "proto" | "auto" | "_zone" | "_dhcp" => true,
        "_switch_proto" => selected != original,
        "_net_device" => selected != "ppp",
        _ if selected != original => false,
        "clientid" => get("sendclientid") == Some("auto"),
        "dns" => matches!(selected, "none" | "static") || get("peerdns") == Some("0"),
        "ip6hint" => get("ip6assign")
            .is_some_and(|s| s.len() == 2 && s.parse::<u8>().is_ok_and(|n| (33..=64).contains(&n))),
        "norelease" | "reqprefix" if matches!(selected, "ppp" | "pppoe") => {
            get("ppp_ipv6") == Some("auto")
        }
        _ => true,
    }
}

pub fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b == b'_' || b.is_ascii_alphanumeric())
}

pub fn device(s: &str) -> bool {
    if let Some(name) = s.strip_prefix('@') {
        return identifier(name);
    }
    !s.is_empty()
        && s.len() <= 15
        && !matches!(s, "." | "..")
        && !s.contains(['/', ':'])
        && !s.chars().any(|ch| ch.is_control() || ch.is_whitespace())
}

fn hex(s: &str) -> bool {
    s.len().is_multiple_of(2) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn problem(key: &str, value: &str) -> Option<&'static str> {
    use super::{
        routing::{address, network},
        unsigned,
    };
    if value.chars().any(char::is_control) {
        return Some("valid string");
    }
    if value.is_empty() {
        return matches!(key, "_modem_device" | "name").then_some("non-empty value");
    }
    match key {
        "name" if !identifier(value) => Some("valid UCI identifier"),
        "name" if value.len() > 15 => Some("The interface name is too long"),
        "_net_device" if !device(value) => Some("valid device name"),
        "_modem_device"
            if !value.starts_with("/dev/") || value.split('/').any(|s| matches!(s, "." | "..")) =>
        {
            Some("valid device name")
        }
        "_zone" if !identifier(value) => Some("valid UCI identifier"),
        "ipaddr" | "gateway" | "netmask" | "broadcast" if !address(value, false) => {
            Some("valid IPv4 address")
        }
        "cidr" if !value.contains('/') || !network(value, false, true) => Some("valid IPv4 CIDR"),
        "ip6addr" | "ip6prefix" if !network(value, true, true) => Some("valid IPv6 address"),
        "ip6gw" if !address(value, true) => Some("valid IPv6 address"),
        "dns" if !network(value, false, true) && !network(value, true, true) => {
            Some("valid IP address")
        }
        "hostname" if value != "*" && !super::hostname(value) => Some("valid hostname"),
        "clientid" | "host_uniq" if !hex(value) => Some("hexadecimal key"),
        "ac_mac" if !super::ipset::mac(value) => Some("valid MAC address"),
        "ip6assign" if !unsigned(value) || !value.parse::<u8>().is_ok_and(|n| n <= 128) => {
            Some("value smaller or equal to %d")
        }
        "ip6hint"
            if !u32::from_str_radix(value.strip_prefix("0x").unwrap_or(value), 16)
                .is_ok_and(|n| n < u32::MAX)
                || value.contains('+') =>
        {
            Some("Expecting a hexadecimal assignment hint")
        }
        "ip6ifaceid"
            if !matches!(value, "eui64" | "random")
                && !value
                    .parse::<std::net::Ipv6Addr>()
                    .is_ok_and(|ip| u128::from(ip) <= u64::MAX as u128) =>
        {
            Some("valid IPv6 host id")
        }
        "demand" | "dns_metric" | "metric" | "_keepalive_failure" | "ip6weight"
            if !unsigned(value) =>
        {
            Some("positive integer value")
        }
        "_keepalive_interval" if !unsigned(value) || value.bytes().all(|b| b == b'0') => {
            Some("value greater or equal to %d")
        }
        "mtu" if !unsigned(value) || !value.parse::<u16>().is_ok_and(|n| n <= 9200) => {
            Some("value smaller or equal to %d")
        }
        _ => None,
    }
}

pub fn pool_visible<'a>(key: &str, get: impl Fn(&str) -> Option<&'a str>, dns_empty: bool) -> bool {
    let downstream = get("master") != Some("1");
    let server = |key| match get(key) {
        Some("server") => true,
        Some("hybrid") => downstream,
        _ => false,
    };
    match key {
        "ndproxy_routing" => matches!(get("ndp"), Some("relay" | "hybrid")),
        "ndproxy_slave" => downstream && matches!(get("ndp"), Some("relay" | "hybrid")),
        "dns" | "dnr" | "domain" => server("ra") || server("dhcpv6"),
        "dns_service" => dns_empty && (server("ra") || server("dhcpv6")),
        "ntp" => server("dhcpv6"),
        "dhcpv6_pd" => get("dhcpv6") == Some("server"),
        "dhcpv6_pd_min_len" => get("dhcpv6") == Some("server") && get("dhcpv6_pd") == Some("1"),
        "ra_preference" => get("ra") == Some("server"),
        "max_valid_lifetime" | "max_preferred_lifetime" | "_ra_pio_flags" => server("ra"),
        _ if key.starts_with("ra_") => server("ra"),
        _ => true,
    }
}

pub fn pool_problem(key: &str, value: &str) -> Option<&'static str> {
    use super::{routing::network, unsigned};
    if value.chars().any(char::is_control) {
        return Some("valid string");
    }
    if value.is_empty() {
        return None;
    }
    let range = |low: u32, high: u32| {
        (!value.parse::<u32>().is_ok_and(|n| n >= low && n <= high) || !unsigned(value))
            .then_some("value between %f and %f")
    };
    match key {
        "leasetime" => {
            let digits = value
                .strip_suffix(['s', 'S', 'm', 'M', 'h', 'H', 'd', 'D', 'w', 'W'])
                .unwrap_or(value);
            (!matches!(value,"infinite"|"deprecated")&&(digits.is_empty()||!digits.bytes().all(|n|n.is_ascii_digit())))
                .then_some("Invalid DHCP lease time format. Use integer values optionally followed by s, m, h, d, or w.")
        }
        "start" if !unsigned(value) && ipv4(value).is_none() => Some("valid IPv4 address"),
        "limit" | "ra_mininterval" | "ra_maxinterval" if !unsigned(value) => {
            Some("positive integer value")
        }
        "netmask" if !network(value, false, true) => Some("valid IPv4 address"),
        "dns" if ipv4(value).is_none() && value.parse::<std::net::Ipv6Addr>().is_err() => {
            Some("valid IP address")
        }
        "domain" if !super::hostname(value) => Some("valid hostname"),
        "ntp" if !super::host(value) => Some("valid hostname or IP address"),
        "ra_pref64" if !network(value, true, false) => Some("valid IPv6 CIDR"),
        "ra_reachabletime" => range(0, 3600000),
        "ra_retranstime" => range(0, 60000),
        "ra_lifetime" => range(0, 9000),
        "ra_hoplimit" => range(0, 255),
        "ra_mtu" => range(1280, 65535),
        "dhcpv6_pd_min_len" => range(1, 64),
        "ipv6_only_preferred" if value != "0" => range(300, 86400),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_converted_dotted_mask_roundtrips() {
        for prefix_len in 0..=32 {
            let bytes = bits(prefix_len);
            assert_eq!(prefix(&Ipv4Addr::from(bytes).to_string()), Some(prefix_len));
            for bit in 0..32 {
                let toggled = bytes ^ (1 << bit);
                if let Some(n) = prefix(&Ipv4Addr::from(toggled).to_string()) {
                    assert_eq!(bits(n), toggled)
                }
            }
        }
        assert_eq!(prefix("255.128.128.0"), None);
        assert_eq!(prefix("255.255.192.192"), None);
        assert_eq!(subnet(&["192.0.2.1/33"], ""), V4Hint::default());
        assert_eq!(subnet(&["192.0.2.1/1.5"], ""), V4Hint::default());
    }
}
