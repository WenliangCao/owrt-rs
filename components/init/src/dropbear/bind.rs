//! Binding never widens a named network to all interfaces. Keep direct
//! device selection separate from the ordered address list: the original
//! uses l3_device for the former but defers only the latter on boot.
use super::Port;
use owrt_ubus::json::Json;
use std::net::IpAddr;

// DROPBEAR_MAX_PORTS in the public image. Duplicate addresses consume slots.
const LIMIT: usize = 10;

#[derive(Debug, PartialEq)]
pub(super) enum Binding<'a> {
    Any,
    Device(&'a str),
    Addresses(Vec<&'a str>),
}

pub(super) fn names(section: &owrt_uci::Section) -> impl Iterator<Item = &str> {
    let one = super::values(section, "DirectInterface")
        .flat_map(str::split_ascii_whitespace)
        .next();
    one.into_iter().chain(
        super::values(section, "Interface")
            .flat_map(str::split_ascii_whitespace)
            .filter(move |_| one.is_none()),
    )
}

fn rows<'a>(table: &'a Json, key: &str) -> &'a [Json] {
    table.get(key).and_then(Json::as_array).unwrap_or_default()
}
fn device<'a>(table: &'a Json, name: &str) -> Option<&'a Json> {
    rows(table, "interface")
        .iter()
        .find(|row| row.get("interface").and_then(Json::as_str) == Some(name))
}
fn addresses(row: &Json) -> impl Iterator<Item = &str> {
    rows(row, "ipv4-address")
        .iter()
        .chain(rows(row, "ipv6-address"))
        .chain(
            rows(row, "ipv6-prefix-assignment")
                .iter()
                .filter_map(|p| p.get("local-address")),
        )
        .filter_map(|p| p.get("address")?.as_str())
        .filter(|addr| {
            addr.parse::<IpAddr>()
                .is_ok_and(|ip| !ip.is_unspecified() && !ip.is_multicast())
        })
}

impl<'a> Binding<'a> {
    pub(super) fn resolve(table: &'a Json, direct: &str, legacy: &str, boot: bool) -> Option<Self> {
        if let Some(id) = direct.split_ascii_whitespace().next() {
            let row = device(table, id)?;
            if !matches!(row.get("up"), Some(Json::Bool(true) | Json::Int(1))) {
                return None;
            }
            let name = row.get("l3_device")?.as_str()?;
            return (!name.is_empty()
                && name.len() <= 15
                && !name
                    .bytes()
                    .any(|b| b.is_ascii_whitespace() || matches!(b, b'/' | b':' | 0)))
            .then_some(Self::Device(name));
        }
        if legacy.split_ascii_whitespace().next().is_none() {
            return Some(Self::Any);
        }
        if boot {
            return None;
        }
        let list: Vec<_> = legacy
            .split_ascii_whitespace()
            .filter_map(|id| device(table, id))
            .flat_map(addresses)
            .take(LIMIT)
            .collect();
        (!list.is_empty()).then_some(Self::Addresses(list))
    }

    pub(super) fn append(self, args: &mut Vec<String>, port: Port<'_>) {
        let port = port.label;
        match self {
            Self::Any => args.extend(["-p".into(), port.to_string()]),
            Self::Device(name) => {
                args.extend(["-l".into(), name.into(), "-p".into(), port.to_string()])
            }
            Self::Addresses(entries) => {
                for addr in entries {
                    args.extend(["-p".into(), format!("{addr}:{port}")]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    const TABLE: &str = r#"{"interface":[{"interface":"lan","up":true,"l3_device":"br-lan","ipv4-address":[{"address":"192.0.2.1"},{"address":"0.0.0.0"}],"ipv6-address":[{"address":"2001:db8::1"},{"address":"::"}],"ipv6-prefix-assignment":[{"local-address":{"address":"2001:db8::2"}}]},{"interface":"off","up":false,"l3_device":"br-old"},{"interface":"nodata","up":true}]}"#;
    #[test]
    fn direct_precedence_and_unresolved_never_widen() {
        let table = parse(TABLE).unwrap();
        for boot in [false, true] {
            assert_eq!(
                Binding::resolve(&table, " lan off", "unknown", boot),
                Some(Binding::Device("br-lan"))
            );
            for id in ["off", "unknown", "nodata"] {
                assert_eq!(Binding::resolve(&table, id, "lan", boot), None);
                assert_eq!(Binding::resolve(&table, "", id, boot), None);
            }
            assert_eq!(
                Binding::resolve(&table, " \t", " \n", boot),
                Some(Binding::Any)
            );
        }
        assert_eq!(Binding::resolve(&table, "", "lan", true), None);
    }
    #[test]
    fn preserve_address_and_prefix_order_and_port_cap() {
        let table = parse(TABLE).unwrap();
        let ips = ["192.0.2.1", "2001:db8::1", "2001:db8::2"];
        assert_eq!(
            Binding::resolve(&table, "", "off lan", false),
            Some(Binding::Addresses(ips.to_vec()))
        );
        for n in 1..17 {
            let repeat = "lan ".repeat(n);
            let got = Binding::resolve(&table, "", &repeat, false).unwrap();
            let expected = ips.into_iter().cycle().take((3 * n).min(10)).collect();
            assert_eq!(got, Binding::Addresses(expected));
        }
    }
}
