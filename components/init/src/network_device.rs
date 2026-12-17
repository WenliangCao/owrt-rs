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
    Ipv4Subnets,
    Ipv6Subnets,
    DelegatedIpv6Masks,
    DnsServers,
    InactiveDnsServers,
    DnsSearch,
    InactiveDnsSearch,
    Ipv6Address,
    DelegatedIpv6Address,
    Ipv6Prefix,
    Ipv6AssignedPrefix,
    Ipv6Prefixes,
    Ipv6AssignedPrefixes,
    Ipv4Addresses,
    Ipv6Addresses,
    DelegatedIpv6Addresses,
    Route(RouteQuery),
    Subnets6(SubnetQuery),
}

#[derive(Clone, Copy)]
pub struct RouteQuery {
    // All four public helpers have fixed target and scope; user input is
    // never formatted into a route condition.
    target: &'static [u8],
    inactive: bool,
    kind: RouteResult,
}

#[derive(Clone, Copy)]
enum RouteResult {
    Gateway,
    Interface,
}

impl RouteQuery {
    fn field(ipv6: bool, inactive: bool, kind: RouteResult) -> Field {
        let target = if ipv6 { b"::".as_slice() } else { b"0.0.0.0" };
        Field::Route(Self {
            target,
            inactive,
            kind,
        })
    }

    fn routes(self, status: &Json) -> impl Iterator<Item = &Json> {
        let owner = if self.inactive {
            status.get("inactive")
        } else {
            Some(status)
        };
        nodes(owner.and_then(|owner| owner.get("route"))).filter(move |route| {
            route.get("target").and_then(Json::as_bytes) == Some(self.target)
                && matches!(route.get("table"), None | Some(Json::Null))
        })
    }

    fn lookup<'a>(self, statuses: &'a Json, interface: &[u8]) -> Option<&'a Json> {
        match self.kind {
            RouteResult::Gateway if interface.is_empty() => {
                self.routes(statuses).find_map(|route| route.get("nexthop"))
            }
            RouteResult::Gateway => nodes(Some(statuses))
                .filter(|status| {
                    status.get("interface").and_then(Json::as_bytes) == Some(interface)
                })
                .find_map(|status| self.routes(status).find_map(|route| route.get("nexthop"))),
            RouteResult::Interface => nodes(Some(statuses)).find_map(|status| {
                self.routes(status).next()?;
                status.get("interface")
            }),
        }
    }
}

#[derive(Clone, Copy)]
pub struct SubnetQuery {
    include_direct: bool,
    first: bool,
}

impl SubnetQuery {
    fn lookup(self, statuses: &Json, interface: &[u8]) -> Option<Vec<u8>> {
        let field = |field| lookup_statuses(statuses, interface, field);
        let mut subnets = Vec::new();
        if self.include_direct
            && let Some(direct) = field(Field::Ipv6Subnets)
        {
            subnets.extend(shell_words(&direct).map(<[u8]>::to_vec));
        }
        if let (Some(delegated), Some(masks)) = (
            field(Field::DelegatedIpv6Addresses),
            field(Field::DelegatedIpv6Masks),
        ) {
            let mut masks = masks.as_slice();
            for addr in shell_words(&delegated) {
                let (mask, remaining) = match masks.iter().position(|&byte| byte == b' ') {
                    Some(index) => (&masks[..index], &masks[index + 1..]),
                    // ${__mask#* } keeps the last item when there are fewer
                    // masks than addresses in the snapshot.
                    None => (masks, masks),
                };
                subnets.push([addr, b"/", mask].concat());
                masks = remaining;
            }
        }
        if subnets.is_empty() {
            return None;
        }
        if self.first {
            let index = subnets
                .iter()
                .enumerate()
                .min_by_key(|(_, value)| subnet_preference(value))
                .map_or(0, |(index, _)| index);
            Some(subnets.swap_remove(index))
        } else {
            Some(subnets.join(&b' '))
        }
    }
}

fn shell_words(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|byte| matches!(byte, b' ' | b'\t' | b'\n'))
        .filter(|word| !word.is_empty())
}

fn subnet_preference(address: &[u8]) -> u8 {
    // Preserve the installed case-sensitive pattern (including its fe90
    // and uppercase behavior), not a new binary CIDR classification.
    match address {
        [b'f', b'e', b'8' | b'a' | b'b', _, b':', ..] => 2,
        [b'f', b'c' | b'd', _, _, b':', ..] => 1,
        _ => 0,
    }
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
            b"ipv4-subnets" => Some(Self::Ipv4Subnets),
            b"both-subnets6" => Some(Self::Subnets6(SubnetQuery {
                include_direct: true,
                first: false,
            })),
            b"both-subnet6" => Some(Self::Subnets6(SubnetQuery {
                include_direct: true,
                first: true,
            })),
            b"delegated-subnets6" => Some(Self::Subnets6(SubnetQuery {
                include_direct: false,
                first: false,
            })),
            b"delegated-subnet6" => Some(Self::Subnets6(SubnetQuery {
                include_direct: false,
                first: true,
            })),
            b"dns-server" => Some(Self::DnsServers),
            b"inactive-dns-server" => Some(Self::InactiveDnsServers),
            b"dns-search" => Some(Self::DnsSearch),
            b"inactive-dns-search" => Some(Self::InactiveDnsSearch),
            b"ipv6-address" => Some(Self::Ipv6Address),
            b"delegated-ipv6-address" => Some(Self::DelegatedIpv6Address),
            b"ipv6-prefix" => Some(Self::Ipv6Prefix),
            b"ipv6-assigned-prefix" => Some(Self::Ipv6AssignedPrefix),
            b"ipv6-prefixes" => Some(Self::Ipv6Prefixes),
            b"ipv6-assigned-prefixes" => Some(Self::Ipv6AssignedPrefixes),
            b"ipv4-addresses" => Some(Self::Ipv4Addresses),
            b"ipv6-addresses" => Some(Self::Ipv6Addresses),
            b"delegated-ipv6-addresses" => Some(Self::DelegatedIpv6Addresses),
            b"gateway4" => Some(RouteQuery::field(false, false, RouteResult::Gateway)),
            b"inactive-gateway4" => Some(RouteQuery::field(false, true, RouteResult::Gateway)),
            b"gateway6" => Some(RouteQuery::field(true, false, RouteResult::Gateway)),
            b"inactive-gateway6" => Some(RouteQuery::field(true, true, RouteResult::Gateway)),
            b"wan4" => Some(RouteQuery::field(false, false, RouteResult::Interface)),
            b"inactive-wan4" => Some(RouteQuery::field(false, true, RouteResult::Interface)),
            b"wan6" => Some(RouteQuery::field(true, false, RouteResult::Interface)),
            b"inactive-wan6" => Some(RouteQuery::field(true, true, RouteResult::Interface)),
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
            Self::Route(_) | Self::Subnets6(_) => {
                unreachable!("aggregate queries traverse the snapshot")
            }
            Self::DnsServers
            | Self::InactiveDnsServers
            | Self::DnsSearch
            | Self::InactiveDnsSearch => {
                let owner = if matches!(self, Self::InactiveDnsServers | Self::InactiveDnsSearch) {
                    status.get("inactive")
                } else {
                    Some(status)
                };
                let key = if matches!(self, Self::DnsServers | Self::InactiveDnsServers) {
                    "dns-server"
                } else {
                    "dns-search"
                };
                wildcard(owner.and_then(|owner| owner.get(key)), |value| {
                    output.value(value);
                });
                return;
            }
            Self::Ipv4Addresses
            | Self::Ipv6Addresses
            | Self::DelegatedIpv6Addresses
            | Self::DelegatedIpv6Masks => {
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
                    let key = if matches!(self, Self::DelegatedIpv6Masks) {
                        "mask"
                    } else {
                        "address"
                    };
                    if let Some(value) = owner.and_then(|owner| owner.get(key)) {
                        output.value(value);
                    }
                });
                return;
            }
            Self::Ipv4Address | Self::Ipv6Address | Self::DelegatedIpv6Address => {
                let key = match self {
                    Self::Ipv4Address => "ipv4-address",
                    Self::Ipv6Address => "ipv6-address",
                    _ => "ipv6-prefix-assignment",
                };
                let mut record = first(status.get(key));
                if matches!(self, Self::DelegatedIpv6Address) {
                    record = record.and_then(|record| record.get("local-address"));
                }
                if let Some(address) = record.and_then(|record| record.get("address")) {
                    output.value(address);
                }
                return;
            }
            Self::Ipv4Subnet
            | Self::Ipv4Subnets
            | Self::Ipv6Subnets
            | Self::Ipv6Prefix
            | Self::Ipv6AssignedPrefix
            | Self::Ipv6Prefixes
            | Self::Ipv6AssignedPrefixes => {
                let key = match self {
                    Self::Ipv4Subnet | Self::Ipv4Subnets => "ipv4-address",
                    Self::Ipv6Subnets => "ipv6-address",
                    Self::Ipv6Prefix | Self::Ipv6Prefixes => "ipv6-prefix",
                    _ => "ipv6-prefix-assignment",
                };
                let records = status.get(key);
                if matches!(
                    self,
                    Self::Ipv4Subnets
                        | Self::Ipv6Subnets
                        | Self::Ipv6Prefixes
                        | Self::Ipv6AssignedPrefixes
                ) {
                    wildcard(records, |record| output.prefix(record));
                } else if let Some(record) = first(records) {
                    output.prefix(record);
                }
                return;
            }
        };
        if let Some(value) = status.get(key) {
            output.value(value);
        }
    }
}

fn first(records: Option<&Json>) -> Option<&Json> {
    records?.as_array()?.first()
}

fn nodes(value: Option<&Json>) -> impl Iterator<Item = &Json> {
    let (array, object) = match value {
        Some(Json::Array(values)) => (values.as_slice(), [].as_slice()),
        Some(Json::Object(values)) => ([].as_slice(), values.as_slice()),
        _ => ([].as_slice(), [].as_slice()),
    };
    array.iter().chain(object.iter().map(|(_, value)| value))
}

fn wildcard(value: Option<&Json>, emit: impl FnMut(&Json)) {
    nodes(value).for_each(emit);
}

struct Output {
    separators: &'static [u8],
    matched: bool,
    tokens: usize,
    bytes: Vec<u8>,
}

impl Output {
    fn token(&mut self, value: impl AsRef<[u8]>) {
        if self.tokens != 0 {
            self.bytes
                .push(self.separators[(self.tokens - 1) % self.separators.len()]);
        }
        self.tokens += 1;
        self.bytes.extend_from_slice(value.as_ref());
    }

    fn prefix(&mut self, record: &Json) {
        if let Json::Object(members) = record {
            // jsonfilter visits matched members in snapshot order.
            for (key, value) in members {
                if matches!(key.as_str(), "address" | "mask") {
                    self.value(value);
                }
            }
        }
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
    Ok(root
        .get("interface")
        .and_then(|statuses| lookup_statuses(statuses, interface, field)))
}

fn lookup_statuses(statuses: &Json, interface: &[u8], field: Field) -> Option<Vec<u8>> {
    if let Field::Subnets6(query) = field {
        return query.lookup(statuses, interface);
    }
    let mut output = Output {
        separators: match field {
            Field::Ipv4Subnet | Field::Ipv6Prefix | Field::Ipv6AssignedPrefix => b"/",
            // jsonfilter cycles separators over flattened hits, not records.
            Field::Ipv4Subnets
            | Field::Ipv6Subnets
            | Field::Ipv6Prefixes
            | Field::Ipv6AssignedPrefixes => b"/ ",
            _ => b" ",
        },
        matched: false,
        tokens: 0,
        bytes: Vec::new(),
    };
    if let Field::Route(query) = field {
        if let Some(value) = query.lookup(statuses, interface) {
            output.value(value);
        }
    } else if interface.is_empty() {
        field.emit(statuses, &mut output);
    } else if let Some(statuses) = statuses.as_array() {
        for status in statuses {
            if status.get("interface").and_then(Json::as_bytes) == Some(interface) {
                field.emit(status, &mut output);
            }
        }
    }
    output.matched.then_some(output.bytes)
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
    fn captured_ipv6_prefix_order_and_alternating_separators() {
        let snapshot = br#"{"interface":[
{"interface":"normal","ipv6-address":[{"address":"2001:db8::5","mask":64}],
 "ipv6-prefix":[{"address":"2001:db8:20::","mask":56},{"address":"2001:db8:30::","mask":60}],
 "ipv6-prefix-assignment":[{"address":"2001:db8:20:f::","mask":64,"local-address":{"address":"2001:db8:20:f::1"}}]},
{"interface":"reordered","ipv6-prefix":[{"mask":56,"address":"2001:db8:20::"},{"address":"2001:db8:30::","mask":60}]},
{"interface":"partial","ipv6-prefix":[{"mask":56},{"address":"2001:db8:20::"},{"mask":60}]},
{"interface":"second","ipv6-address":[{},{"address":"2001:db8::9"}],"ipv6-prefix":[{},{"address":"2001:db8:20::","mask":56}]},
{"interface":"object","ipv6-prefix":{"x":{"address":"2001:db8:20::","mask":56}}},
{"interface":"empty","ipv6-address":[{"address":""}],"ipv6-prefix-assignment":[{"local-address":{"address":"2001:db8:20::1"}}]},
{"interface":"null","ipv6-address":[{"address":null}],"ipv6-prefix-assignment":[{"local-address":{"address":"2001:db8:20::1"}}]},
{"interface":"search","dns-search":["single.test","suffix.test"],"inactive":{"dns-search":["inactive.test"]}},
{"interface":"search-empty","dns-search":[""],"inactive":{"dns-search":["inactive.test"]}}
]}"#;
        for (selector, field, expected) in [
            ("normal", Field::Ipv6Address, Some("2001:db8::5")),
            (
                "normal",
                Field::DelegatedIpv6Address,
                Some("2001:db8:20:f::1"),
            ),
            ("normal", Field::Ipv6Prefix, Some("2001:db8:20::/56")),
            (
                "normal",
                Field::Ipv6AssignedPrefix,
                Some("2001:db8:20:f::/64"),
            ),
            (
                "normal",
                Field::Ipv6AssignedPrefixes,
                Some("2001:db8:20:f::/64"),
            ),
            (
                "normal",
                Field::Ipv6Prefixes,
                Some("2001:db8:20::/56 2001:db8:30::/60"),
            ),
            (
                "reordered",
                Field::Ipv6Prefixes,
                Some("56/2001:db8:20:: 2001:db8:30::/60"),
            ),
            ("partial", Field::Ipv6Prefix, Some("56")),
            ("partial", Field::Ipv6Prefixes, Some("56/2001:db8:20:: 60")),
            ("second", Field::Ipv6Address, None),
            ("second", Field::Ipv6Prefix, None),
            ("second", Field::Ipv6Prefixes, Some("2001:db8:20::/56")),
            ("object", Field::Ipv6Prefix, None),
            ("object", Field::Ipv6Prefixes, Some("2001:db8:20::/56")),
            ("empty", Field::Ipv6Address, Some("")),
            ("null", Field::Ipv6Address, Some("")),
            ("search", Field::DnsSearch, Some("single.test suffix.test")),
            ("search", Field::InactiveDnsSearch, Some("inactive.test")),
            ("search-empty", Field::DnsSearch, Some("")),
        ] {
            assert_eq!(
                lookup(snapshot, selector.as_bytes(), field).unwrap(),
                expected.map(|value| value.as_bytes().to_vec())
            );
        }
    }

    #[test]
    fn captured_route_predicates_first_match_and_inactive_scopes() {
        let route = |row, key: &[u8], expected: Option<&str>| {
            assert_eq!(
                lookup(row, b"a", Field::parse(key).unwrap()).unwrap(),
                expected.map(|value| value.as_bytes().to_vec())
            );
        };
        let no_routes = br#"{"interface":[{"interface":"a","route":[{"target":"0.0.0.0","table":false,"nexthop":"skip"},{"target":"0.0.0.0","table":0,"nexthop":"skip"},{"target":"0.0.0.0","table":"","nexthop":"skip"},{"target":"0.0.0.0","table":[],"nexthop":"skip"},{"target":"0.0.0.0","table":{},"nexthop":"skip"}],"inactive":{"route":[{"target":"0.0.0.0","nexthop":"192.0.2.1"}]}},{"interface":"b","route":[{"target":"::","nexthop":"fe80::1"}]}]}"#.as_slice();
        route(no_routes, b"gateway4", None);
        route(no_routes, b"inactive-gateway4", Some("192.0.2.1"));
        route(no_routes, b"gateway6", None);
        route(no_routes, b"wan4", None);
        route(no_routes, b"inactive-wan4", Some("a"));
        route(no_routes, b"wan6", Some("b"));
        let named = br#"{"interface":[{"interface":"a","route":[{"target":"0.0.0.0"},{"target":"0.0.0.0","table":null,"nexthop":""},{"target":"0.0.0.0","nexthop":"too-late"},{"target":"::","nexthop":null},{"target":"::","nexthop":"too-late"}]},{"interface":"a","route":[{"target":"0.0.0.0","nexthop":"duplicate"}]}]}"#.as_slice();
        route(named, b"gateway4", Some(""));
        route(named, b"gateway6", Some(""));
        let without_hop = br#"{"interface":[{"interface":"a","route":[{"target":"0.0.0.0"}]},{"interface":"b","route":[{"target":"0.0.0.0","nexthop":"192.0.2.1"}]}]}"#.as_slice();
        route(without_hop, b"gateway4", None);
        route(without_hop, b"wan4", Some("a"));
        let object_route = br#"{"interface":[{"interface":"a","route":{"entry":{"target":"0.0.0.0","netmask":24,"nexthop":"192.0.2.9"}}}]}"#.as_slice();
        route(object_route, b"gateway4", Some("192.0.2.9"));
        route(object_route, b"wan4", Some("a"));
    }

    #[test]
    fn captured_subnet_tokens_keep_flattening_and_parallel_delegation_fields() {
        let snapshot = br#"{"interface":[
{"interface":"normal","ipv4-address":[{"address":"192.0.2.9","mask":24},{"address":"192.0.2.10","mask":32}],
 "ipv6-address":[{"address":"fe80::1","mask":64},{"address":"fd11::1","mask":64},{"address":"2001:db8::1","mask":64}],
 "ipv6-prefix-assignment":[{"mask":56,"local-address":{"address":"2001:db8:20::1"}}]},
{"interface":"sparse","ipv4-address":[{"mask":24},{"address":"192.0.2.9"},{"mask":32}],
 "ipv6-address":[{"mask":48},{"address":"2001:db8::1"},{"mask":64}],
 "ipv6-prefix-assignment":[{"mask":56},{"mask":57,"local-address":{"address":"2001:db8:20::1"}},
 {"local-address":{"address":"2001:db8:30::1"}},{"local-address":{"address":"2001:db8:40::1"}}]},
{"interface":"null","ipv4-address":[{"address":null,"mask":null},{"address":"","mask":0}],"ipv6-address":[{"address":null,"mask":null},{"address":"","mask":0}]},
{"interface":"object","ipv4-address":{"x":{"address":"192.0.2.9","mask":24}},"ipv6-prefix-assignment":{"x":{"mask":56}}}
]}"#;
        for (selector, field, expected) in [
            (
                "normal",
                Field::Ipv4Subnets,
                Some("192.0.2.9/24 192.0.2.10/32"),
            ),
            (
                "normal",
                Field::Ipv6Subnets,
                Some("fe80::1/64 fd11::1/64 2001:db8::1/64"),
            ),
            ("normal", Field::DelegatedIpv6Masks, Some("56")),
            ("sparse", Field::Ipv4Subnets, Some("24/192.0.2.9 32")),
            ("sparse", Field::Ipv6Subnets, Some("48/2001:db8::1 64")),
            (
                "sparse",
                Field::DelegatedIpv6Addresses,
                Some("2001:db8:20::1 2001:db8:30::1 2001:db8:40::1"),
            ),
            ("sparse", Field::DelegatedIpv6Masks, Some("56 57")),
            ("null", Field::Ipv4Subnets, Some("/0")),
            ("null", Field::Ipv6Subnets, Some("/0")),
            ("object", Field::Ipv4Subnets, Some("192.0.2.9/24")),
            ("object", Field::DelegatedIpv6Masks, Some("56")),
            ("missing", Field::Ipv6Subnets, None),
        ] {
            assert_eq!(
                lookup(snapshot, selector.as_bytes(), field).unwrap(),
                expected.map(|value| value.as_bytes().to_vec())
            );
        }
    }

    #[test]
    fn captured_ipv6_subnet_assembly_and_preference_use_one_snapshot() {
        let snapshot = br#"{"interface":[
{"interface":"normal","ipv6-address":[{"address":"fe80::1","mask":64},{"address":"fd11::1","mask":64},{"address":"2001:db8::1","mask":64}],
 "ipv6-prefix-assignment":[{"mask":56,"local-address":{"address":"2001:db8:20::1"}}]},
{"interface":"sparse","ipv6-address":[{"mask":48},{"address":"2001:db8::1"},{"mask":64}],
 "ipv6-prefix-assignment":[{"mask":56},{"mask":57,"local-address":{"address":"2001:db8:20::1"}},
 {"local-address":{"address":"2001:db8:30::1"}},{"local-address":{"address":"2001:db8:40::1"}}]},
{"interface":"link","ipv6-address":[{"address":"fe80::1","mask":64},{"address":"fe80::2","mask":64}]},
{"interface":"local","ipv6-address":[{"address":"fe80::1","mask":64},{"address":"fd11::1","mask":64},{"address":"fd11::2","mask":64}]},
{"interface":"pattern","ipv6-address":[{"address":"fe90::1","mask":64},{"address":"FD11::1","mask":64},{"address":"2001:db8::1","mask":64}]},
{"interface":"no-mask","ipv6-prefix-assignment":[{"local-address":{"address":"2001:db8:20::1"}}]},
{"interface":"null-mask","ipv6-prefix-assignment":[{"mask":null,"local-address":{"address":"2001:db8:20::1"}}]}
]}"#;
        for (selector, field, expected) in [
            (
                "normal",
                b"both-subnets6".as_slice(),
                Some("fe80::1/64 fd11::1/64 2001:db8::1/64 2001:db8:20::1/56"),
            ),
            ("normal", b"both-subnet6", Some("2001:db8::1/64")),
            ("normal", b"delegated-subnet6", Some("2001:db8:20::1/56")),
            ("sparse", b"both-subnet6", Some("48/2001:db8::1")),
            (
                "sparse",
                b"delegated-subnets6",
                Some("2001:db8:20::1/56 2001:db8:30::1/57 2001:db8:40::1/57"),
            ),
            ("link", b"both-subnet6", Some("fe80::1/64")),
            ("local", b"both-subnet6", Some("fd11::1/64")),
            ("pattern", b"both-subnet6", Some("fe90::1/64")),
            ("no-mask", b"both-subnet6", None),
            ("null-mask", b"both-subnet6", Some("2001:db8:20::1/")),
            ("absent", b"both-subnet6", None),
        ] {
            assert_eq!(
                lookup(snapshot, selector.as_bytes(), Field::parse(field).unwrap()).unwrap(),
                expected.map(|value| value.as_bytes().to_vec())
            );
        }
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
