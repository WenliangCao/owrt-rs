//! Parse the caller's existing snapshot. Never refresh it or invoke ubus here.
use owrt_ubus::json::{self, Json};
use std::io::{self, Write};

pub const ACTION: &str = "--network-field-query";

#[derive(Clone, Copy)]
pub enum Field {
    L3Device,
    Device,
    Protocol,
    Up,
    Uptime,
    Metric,
    Ipv4Address,
    Ipv4Subnet,
    DnsServers,
    InactiveDnsServers,
    Ipv4Addresses,
    Ipv6Addresses,
    DelegatedIpv6Addresses,
}

impl Field {
    pub fn parse(token: &[u8]) -> Option<Self> {
        match token {
            b"l3_device" => Some(Self::L3Device),
            b"device" => Some(Self::Device),
            b"proto" => Some(Self::Protocol),
            b"up" => Some(Self::Up),
            b"uptime" => Some(Self::Uptime),
            b"metric" => Some(Self::Metric),
            b"ipv4-address" => Some(Self::Ipv4Address),
            b"ipv4-subnet" => Some(Self::Ipv4Subnet),
            b"dns-server" => Some(Self::DnsServers),
            b"inactive-dns-server" => Some(Self::InactiveDnsServers),
            b"ipv4-addresses" => Some(Self::Ipv4Addresses),
            b"ipv6-addresses" => Some(Self::Ipv6Addresses),
            b"delegated-ipv6-addresses" => Some(Self::DelegatedIpv6Addresses),
            _ => None,
        }
    }

    fn emit(self, status: &Json, output: &mut Output) {
        let key = match self {
            Self::L3Device => "l3_device",
            Self::Device => "device",
            Self::Protocol => "proto",
            Self::Up => "up",
            Self::Uptime => "uptime",
            Self::Metric => "metric",
            Self::DnsServers | Self::InactiveDnsServers => {
                let owner = if matches!(self, Self::InactiveDnsServers) {
                    status.get("inactive")
                } else {
                    Some(status)
                };
                wildcard(owner.and_then(|owner| owner.get("dns-server")), |value| {
                    output.value(value);
                });
                return;
            }
            Self::Ipv4Addresses | Self::Ipv6Addresses | Self::DelegatedIpv6Addresses => {
                let key = match self {
                    Self::Ipv4Addresses => "ipv4-address",
                    Self::Ipv6Addresses => "ipv6-address",
                    _ => "ipv6-prefix-assignment",
                };
                wildcard(status.get(key), |record| {
                    let owner = if matches!(self, Self::DelegatedIpv6Addresses) {
                        record.get("local-address")
                    } else {
                        Some(record)
                    };
                    if let Some(address) = owner.and_then(|owner| owner.get("address")) {
                        output.value(address);
                    }
                });
                return;
            }
            Self::Ipv4Address | Self::Ipv4Subnet => {
                let Some(first) = status
                    .get("ipv4-address")
                    .and_then(Json::as_array)
                    .and_then(|values| values.first())
                else {
                    return;
                };
                if matches!(self, Self::Ipv4Address) {
                    if let Some(address) = first.get("address") {
                        output.value(address);
                    }
                } else if let Json::Object(members) = first {
                    // jsonfilter visits matched members in snapshot order,
                    // not the listed order of the field selector.
                    for (key, value) in members {
                        if matches!(key.as_str(), "address" | "mask") {
                            output.value(value);
                        }
                    }
                }
                return;
            }
        };
        if let Some(value) = status.get(key) {
            output.value(value);
        }
    }
}

fn wildcard(value: Option<&Json>, mut emit: impl FnMut(&Json)) {
    match value {
        Some(Json::Array(values)) => values.iter().for_each(emit),
        Some(Json::Object(values)) => values.iter().for_each(|(_, value)| emit(value)),
        _ => {}
    }
}

struct Output {
    separator: u8,
    matched: bool,
    has_token: bool,
    bytes: Vec<u8>,
}

impl Output {
    fn token(&mut self, value: impl AsRef<[u8]>) {
        if self.has_token {
            self.bytes.push(self.separator);
        }
        self.has_token = true;
        self.bytes.extend_from_slice(value.as_ref());
    }

    fn value(&mut self, value: &Json) {
        self.matched = true;
        match value {
            Json::Null => {}
            Json::Bool(value) => self.token(if *value { b"1" } else { b"0" }),
            Json::Int(value) => self.token(value.to_string()),
            Json::Float(value) => self.token(format!("{value:.6}")),
            Json::Str(_) | Json::Bytes(_) => {
                if let Some(value) = value.as_bytes() {
                    self.token(value.split(|byte| *byte == 0).next().unwrap_or_default());
                }
            }
            Json::Array(values) => {
                for index in 0..values.len() {
                    self.token(index.to_string());
                }
            }
            Json::Object(values) => {
                for (key, _) in values {
                    self.token(key);
                }
            }
        }
    }
}

fn lookup(snapshot: &[u8], interface: &[u8], field: Field) -> Result<Option<Vec<u8>>, String> {
    let root = json::parse_bytes(if snapshot.is_empty() { b"{}" } else { snapshot })?;
    let Some(statuses) = root.get("interface") else {
        return Ok(None);
    };
    let mut output = Output {
        separator: if matches!(field, Field::Ipv4Subnet) {
            b'/'
        } else {
            b' '
        },
        matched: false,
        has_token: false,
        bytes: Vec::new(),
    };
    if interface.is_empty() {
        field.emit(statuses, &mut output);
    } else if let Some(statuses) = statuses.as_array() {
        for status in statuses {
            if status.get("interface").and_then(Json::as_bytes) == Some(interface) {
                field.emit(status, &mut output);
            }
        }
    }
    Ok(output.matched.then_some(output.bytes))
}

pub fn run(
    snapshot: &[u8],
    interface: &[u8],
    field: Field,
    mut stdout: impl Write,
) -> io::Result<u8> {
    let Some(value) = lookup(snapshot, interface, field).map_err(io::Error::other)? else {
        return Ok(1);
    };
    stdout.write_all(&value)?;
    stdout.flush()?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_snapshot_status_order_empty_and_nonstring_values() {
        let snapshot = br#"{"interface":[
{"interface":"wan","l3_device":"eth0.35","device":"eth0"},
{"interface":"dup","l3_device":""},{"interface":"dup","l3_device":"e1"},{"interface":"dup","l3_device":""},
{"interface":"empty","l3_device":""},{"interface":"null","l3_device":null},{"interface":"missing"},
{"interface":"number","l3_device":4294967296},{"interface":"float","l3_device":1.25},
{"interface":"bool","l3_device":false},{"interface":"array","l3_device":["e1","e2"]},
{"interface":"object","l3_device":{"a":"e1","b":"e2"}},{"interface":"quoted","l3_device":"a' b\n"}
]}"#;
        for (selector, expected) in [
            ("wan", Some("eth0.35")),
            ("dup", Some(" e1 ")),
            ("empty", Some("")),
            ("null", Some("")),
            ("missing", None),
            ("absent", None),
            ("", None),
            ("number", Some("4294967296")),
            ("float", Some("1.250000")),
            ("bool", Some("0")),
            ("array", Some("0 1")),
            ("object", Some("a b")),
            ("quoted", Some("a' b\n")),
        ] {
            let mut out = Vec::new();
            assert_eq!(
                run(snapshot, selector.as_bytes(), Field::L3Device, &mut out).unwrap(),
                u8::from(expected.is_none())
            );
            assert_eq!(out, expected.unwrap_or_default().as_bytes());
        }
        assert_eq!(
            lookup(
                br#"{"interface":{"l3_device":"plain"}}"#,
                b"",
                Field::L3Device
            )
            .unwrap(),
            Some(b"plain".to_vec())
        );
        assert!(lookup(b"{oops", b"wan", Field::L3Device).is_err());
    }

    #[test]
    fn fixed_fields_share_the_exact_snapshot_semantics_without_cross_fallback() {
        let snapshot = br#"{"interface":[
{"interface":"wan","device":"eth0","l3_device":"pppoe-wan","proto":"dhcp"},
{"interface":"dup","device":"eth1","proto":""},
{"interface":"dup","device":"eth2","proto":"static"},
{"interface":"empty","device":"","proto":""},
{"interface":"missing","l3_device":"no-fallback"},
{"interface":"odd","device":["a","b"],"proto":{"a":1,"b":2}},
{"interface":"nil","device":null,"proto":null},
{"interface":"space","device":"e1 e2\n","proto":"p q\n"}
]}"#;
        for (selector, device, proto) in [
            ("wan", Some("eth0"), Some("dhcp")),
            ("dup", Some("eth1 eth2"), Some(" static")),
            ("empty", Some(""), Some("")),
            ("missing", None, None),
            ("absent", None, None),
            ("odd", Some("0 1"), Some("a b")),
            ("nil", Some(""), Some("")),
            ("space", Some("e1 e2\n"), Some("p q\n")),
            ("", None, None),
        ] {
            for (field, expected) in [(Field::Device, device), (Field::Protocol, proto)] {
                let mut out = Vec::new();
                assert_eq!(
                    run(snapshot, selector.as_bytes(), field, &mut out).unwrap(),
                    u8::from(expected.is_none())
                );
                assert_eq!(out, expected.unwrap_or_default().as_bytes());
            }
        }
        assert!(Field::parse(b"interface[0]").is_none());
    }

    #[test]
    fn captured_interface_state_uptime_and_metric_scalar_semantics() {
        let snapshot = br#"{"interface":[
{"interface":"normal","up":true,"uptime":20,"metric":0},
{"interface":"off","up":false,"uptime":0,"metric":123},
{"interface":"integer","up":1,"uptime":-1,"metric":null},
{"interface":"string","up":"1","uptime":"3 4","metric":""},
{"interface":"float","up":1.0,"uptime":1.5,"metric":true},
{"interface":"dup","up":true,"metric":5},{"interface":"dup","up":true,"metric":7},
{"interface":"container","up":["a","b"],"uptime":{"key":9},"metric":[4,5]}
]}"#;
        for (selector, up, uptime, metric) in [
            ("normal", Some("1"), Some("20"), Some("0")),
            ("off", Some("0"), Some("0"), Some("123")),
            ("integer", Some("1"), Some("-1"), Some("")),
            ("string", Some("1"), Some("3 4"), Some("")),
            ("float", Some("1.000000"), Some("1.500000"), Some("1")),
            ("dup", Some("1 1"), None, Some("5 7")),
            ("container", Some("0 1"), Some("key"), Some("0 1")),
            ("missing", None, None, None),
            ("", None, None, None),
        ] {
            for (field, expected) in [
                (Field::Up, up),
                (Field::Uptime, uptime),
                (Field::Metric, metric),
            ] {
                assert_eq!(
                    lookup(snapshot, selector.as_bytes(), field).unwrap(),
                    expected.map(|value| value.as_bytes().to_vec())
                );
            }
        }
        assert!(lookup(b"{", b"normal", Field::Up).is_err());
    }

    #[test]
    fn ipv4_first_address_subnet_and_match_output_follow_original_order() {
        let snapshot = br#"{"interface":[
{"interface":"wan","ipv4-address":[{"address":"192.0.2.1","mask":24},{"address":"192.0.2.2","mask":25}]},
{"interface":"dup","ipv4-address":[{"mask":26,"address":"192.0.2.3"}]},
{"interface":"dup","ipv4-address":[{"address":"192.0.2.4","mask":27}]},
{"interface":"maskonly","ipv4-address":[{"mask":24}]},
{"interface":"null","ipv4-address":[{"address":null,"mask":null}],"l3_device":null},
{"interface":"null","l3_device":"x"},
{"interface":"null","l3_device":[]},
{"interface":"empty","ipv4-address":[{"address":"","mask":0}]},
{"interface":"notarr","ipv4-address":{"0":{"address":"192.0.2.6"}}},
{"interface":"odd","ipv4-address":[{"address":["a","b"],"mask":{"a":1,"b":2}}]}
]}"#;
        for (selector, addr, subnet) in [
            ("wan", Some("192.0.2.1"), Some("192.0.2.1/24")),
            (
                "dup",
                Some("192.0.2.3 192.0.2.4"),
                Some("26/192.0.2.3/192.0.2.4/27"),
            ),
            ("maskonly", None, Some("24")),
            ("null", Some(""), Some("")),
            ("empty", Some(""), Some("/0")),
            ("notarr", None, None),
            ("odd", Some("0 1"), Some("0/1/a/b")),
        ] {
            for (field, expected) in [(Field::Ipv4Address, addr), (Field::Ipv4Subnet, subnet)] {
                assert_eq!(
                    lookup(snapshot, selector.as_bytes(), field).unwrap(),
                    expected.map(|value| value.as_bytes().to_vec())
                );
            }
        }
        assert_eq!(
            lookup(snapshot, b"null", Field::L3Device).unwrap(),
            Some(b"x".to_vec())
        );
    }

    #[test]
    fn dns_arrays_and_objects_emit_values_and_keep_inactive_separate() {
        let snapshot = br#"{"interface":[
{"interface":"wan","dns-server":["192.0.2.1","2001:db8::1"],"inactive":{"dns-server":["192.0.2.2"]}},
{"interface":"empty","dns-server":[],"inactive":{"dns-server":["192.0.2.2"]}},
{"interface":"literalempty","dns-server":[""],"inactive":{"dns-server":["192.0.2.2"]}},
{"interface":"null","dns-server":[null],"inactive":{"dns-server":["192.0.2.2"]}},
{"interface":"object","dns-server":{"a":"192.0.2.6","b":"192.0.2.7"}},
{"interface":"scalar","dns-server":"192.0.2.8"},
{"interface":"dup","dns-server":["2001:db8::1","192.0.2.1"]},
{"interface":"dup","dns-server":["192.0.2.1"]}
]}"#;
        for (selector, active, inactive) in [
            ("wan", Some("192.0.2.1 2001:db8::1"), Some("192.0.2.2")),
            ("empty", None, Some("192.0.2.2")),
            ("literalempty", Some(""), Some("192.0.2.2")),
            ("null", Some(""), Some("192.0.2.2")),
            ("object", Some("192.0.2.6 192.0.2.7"), None),
            ("scalar", None, None),
            ("dup", Some("2001:db8::1 192.0.2.1 192.0.2.1"), None),
        ] {
            for (field, expected) in [
                (Field::DnsServers, active),
                (Field::InactiveDnsServers, inactive),
            ] {
                assert_eq!(
                    lookup(snapshot, selector.as_bytes(), field).unwrap(),
                    expected.map(|value| value.as_bytes().to_vec())
                );
            }
        }
    }

    #[test]
    fn address_lists_preserve_duplicates_and_keep_prefix_assignments_separate() {
        let snapshot = br#"{"interface":[
{"interface":"wan","ipv4-address":[{"address":"192.0.2.1"},{"address":"192.0.2.2"}],
"ipv6-address":[{"address":"2001:db8::1"},{"address":"fe80::1"}],
"ipv6-prefix-assignment":[{"local-address":{"address":"2001:db8:2::1"}},{"local-address":{"address":"fe80::1"}}]},
{"interface":"duplicate","ipv6-address":[{"address":"a"}],"ipv6-prefix-assignment":[{"local-address":{"address":"x"}}]},
{"interface":"duplicate","ipv6-address":[{"address":"b"}],"ipv6-prefix-assignment":[{"local-address":{"address":"y"}}]},
{"interface":"empty","ipv4-address":[{"address":""}],"ipv6-address":[{}],"ipv6-prefix-assignment":[{"address":"not-local"}]},
{"interface":"space","ipv4-address":[{"address":"a b\n"}],"ipv6-address":[{"address":"a b\n\t  c"}],"ipv6-prefix-assignment":[{"local-address":{"address":"x  y"}}]}
]}"#;
        for (selector, v4, v6, delegated) in [
            (
                "wan",
                Some("192.0.2.1 192.0.2.2"),
                Some("2001:db8::1 fe80::1"),
                Some("2001:db8:2::1 fe80::1"),
            ),
            ("duplicate", None, Some("a b"), Some("x y")),
            ("empty", Some(""), None, None),
            ("space", Some("a b\n"), Some("a b\n\t  c"), Some("x  y")),
            ("absent", None, None, None),
        ] {
            for (field, expected) in [
                (Field::Ipv4Addresses, v4),
                (Field::Ipv6Addresses, v6),
                (Field::DelegatedIpv6Addresses, delegated),
            ] {
                assert_eq!(
                    lookup(snapshot, selector.as_bytes(), field).unwrap(),
                    expected.map(|value| value.as_bytes().to_vec())
                );
            }
        }
    }
}
