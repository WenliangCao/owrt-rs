//! Preparse the interface dump once. A route may not borrow a more
//! specific prefix, and equal-length matches keep dump order.
use super::{Json, field};
use std::net::IpAddr;

struct Prefix<'a> {
    name: &'a str,
    devices: [&'a str; 2],
    address: IpAddr,
    length: u8,
}

#[derive(Default)]
pub(super) struct Networks<'a>(Vec<Prefix<'a>>);

impl<'a> Networks<'a> {
    pub(super) fn read(dump: &'a Json) -> Self {
        let mut result = Self::default();
        let interfaces = dump
            .get("interface")
            .and_then(Json::as_array)
            .unwrap_or_default();
        for interface in interfaces {
            let name = field(interface, "interface");
            let devices = [field(interface, "l3_device"), field(interface, "device")];
            for key in [
                "ipv4-address",
                "ipv6-address",
                "ipv6-prefix",
                "ipv6-prefix-assignment",
                "route",
            ] {
                let Some(entries) = interface.get(key).and_then(Json::as_array) else {
                    continue;
                };
                for entry in entries {
                    let addr = match field(entry, "address") {
                        "" => field(entry, "target"),
                        s => s,
                    };
                    let Ok(address) = addr.parse::<IpAddr>() else {
                        continue;
                    };
                    let length = match entry.get("mask") {
                        Some(Json::Int(value)) => u8::try_from(*value).ok(),
                        Some(Json::Str(value)) => value.parse().ok(),
                        _ => None,
                    };
                    let Some(length) = length else { continue };
                    result.0.push(Prefix {
                        name,
                        devices,
                        address,
                        length,
                    });
                }
            }
        }
        result
    }

    pub(super) fn label(&self, device: &str, dest: &str) -> String {
        let (host, mask) = dest
            .split_once('/')
            .map_or((dest, None), |(a, m)| (a, m.parse::<u8>().ok()));
        let mut best: Option<&Prefix<'_>> = None;
        if !device.is_empty()
            && let Ok(ip) = host.parse::<IpAddr>()
        {
            for prefix in &self.0 {
                if best.is_some_and(|p| p.length >= prefix.length)
                    || mask.is_some_and(|m| m < prefix.length)
                    || !prefix.devices.contains(&device)
                {
                    continue;
                }
                let same_bits = match (ip, prefix.address) {
                    (IpAddr::V4(a), IpAddr::V4(b)) => (a.to_bits() ^ b.to_bits()).leading_zeros(),
                    (IpAddr::V6(a), IpAddr::V6(b)) => (a.to_bits() ^ b.to_bits()).leading_zeros(),
                    _ => continue,
                };
                if same_bits >= u32::from(prefix.length) {
                    best = Some(prefix);
                }
            }
        }
        match best.map(|p| p.name) {
            Some(name) if !name.is_empty() => name.into(),
            _ if device.is_empty() => "(undefined)".into(),
            _ => format!("({device})"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_most_specific_family_and_device_match() {
        let dump=owrt_ubus::json::parse(r#"{"interface":[
            {"interface":"default","device":"wan","route":[{"target":"0.0.0.0","mask":0}]},
            {"interface":"one","l3_device":"wan","device":"raw","ipv4-address":[{"address":"192.0.2.3","mask":24}],"ipv6-prefix-assignment":[{"address":"2001:db8::","mask":64}]},
            {"interface":"two","device":"wan","route":[{"target":"192.0.2.0","mask":24},{"target":"192.0.2.5","mask":32},{"target":"2001:db8::4","mask":128}]}
        ]}"#).unwrap();
        let names = Networks::read(&dump);
        for (device, target, expected) in [
            ("wan", "192.0.2.5", "two"),
            ("wan", "192.0.2.6", "one"),
            ("raw", "192.0.2.6", "one"),
            ("wan", "192.0.2.0/24", "one"),
            ("wan", "192.0.2.0/23", "default"),
            ("wan", "2001:db8::4", "two"),
            ("wan", "2001:db8::5", "one"),
            ("wan", "2001:db8:1::5", "(wan)"),
            ("other", "192.0.2.5", "(other)"),
            ("wan", "0.0.0.0/0", "default"),
        ] {
            assert_eq!(names.label(device, target), expected);
        }
    }
}
