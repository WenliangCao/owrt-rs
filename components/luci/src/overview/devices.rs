//! Project only display names and RPC device identifiers. Neither the
//! wireless configuration nor the runtime radio record is a browser DTO.
use super::{Call, Json, Session, config, feature, fetch, field, members, num, rows};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    Bandwidth,
    Wireless,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub name: String,
    pub title: String,
    pub radio: bool,
}

fn numbered(name: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|tail| tail.as_bytes().first().is_some_and(u8::is_ascii_digit))
    })
}

fn ignored(name: &str) -> bool {
    name.is_empty()
        || name == "lo"
        || numbered(
            name,
            &[
                "wmaster", "wifi", "hwsim", "imq", "ifb", "mon.wlan", "sit", "gre", "gretap",
                "ip6gre", "ip6tnl", "tunl",
            ],
        )
}

fn wireless(name: &str) -> bool {
    numbered(name, &["wlan", "wl", "ath"])
        || name.split_once(".network").is_some_and(|(base, id)| {
            !base.is_empty()
                && base.bytes().all(|c| c == b'_' || c.is_ascii_alphanumeric())
                && id.as_bytes().first().is_some_and(u8::is_ascii_digit)
        })
}

fn flag(record: &Json, name: &str) -> bool {
    matches!(record.get(name), Some(Json::Bool(true) | Json::Int(1)))
}

fn up(record: &Json) -> bool {
    record.get("flags").is_some_and(|f| flag(f, "up"))
}

fn sections<'a>(config: &'a Json, kind: &str) -> Vec<(&'a str, &'a Json)> {
    let mut records: Vec<_> = members(config)
        .iter()
        .filter(|(_, v)| field(v, ".type") == kind)
        .map(|(id, v)| (id.as_str(), v))
        .collect();
    records.sort_by_key(|(_, v)| num(v, ".index"));
    records
}

pub(crate) fn radio_setting<'a>(runtime: &'a Json, section: &'a Json, key: &str) -> &'a str {
    runtime
        .get("config")
        .map(|v| field(v, key))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| field(section, key))
}

/// netifd's physical name and LuCI's logical network id are not
/// interchangeable. Count disabled siblings too when assigning the id.
pub(crate) fn wifi_ifname<'a>(
    net: &'a Json,
    radio: &str,
    ordinal: usize,
) -> std::borrow::Cow<'a, str> {
    let mut name = field(net, "ifname");
    if name.is_empty() {
        name = net.get("iwinfo").map_or("", |v| field(v, "ifname"));
    }
    if name.is_empty() || numbered(name, &["wifi", "radio"]) {
        return format!("{radio}.network{ordinal}").into();
    }
    name.into()
}

fn project(
    view: View,
    devices: &Json,
    network: &Json,
    radios: &Json,
    wifi: &Json,
) -> Vec<Endpoint> {
    let mut endpoints = Vec::new();
    if view == View::Bandwidth {
        let configured: HashSet<_> = sections(network, "device")
            .into_iter()
            .filter(|(_, v)| !field(v, "type").is_empty())
            .map(|(_, v)| field(v, "name"))
            .collect();
        for (name, dev) in members(devices) {
            if ignored(name)
                || !up(dev)
                || ((wireless(name) || flag(dev, "wireless"))
                    && !configured.contains(name.as_str()))
            {
                continue;
            }
            endpoints.push(Endpoint {
                name: name.clone(),
                title: name.clone(),
                radio: false,
            });
        }
    }
    let ifaces = sections(wifi, "wifi-iface");
    for (id, device) in sections(wifi, "wifi-device") {
        let radio = radios.get(id).unwrap_or(&Json::Null);
        if flag(radio, "disabled") || (view == View::Wireless && field(device, "disabled") == "1") {
            continue;
        }
        let mut count = 0;
        for (index, &(sid, section)) in ifaces.iter().enumerate() {
            if field(section, "device") != id {
                continue;
            }
            count += 1;
            if field(section, "disabled") == "1" {
                continue;
            }
            let net = rows(radio, "interfaces")
                .iter()
                .find(|runtime| {
                    let name = field(runtime, "section");
                    name == sid
                        || (flag(section, ".anonymous") && name == format!("@wifi-iface[{index}]"))
                })
                .unwrap_or(&Json::Null);
            let endpoint = wifi_ifname(net, id, count);
            let name = endpoint.as_ref();
            if view == View::Bandwidth && !devices.get(name).is_some_and(up) {
                continue;
            }
            let mesh = radio_setting(net, section, "mode") == "mesh";
            let ssid = if mesh {
                ""
            } else {
                radio_setting(net, section, "ssid")
            };
            let title = match (view, ssid) {
                (View::Bandwidth, "") => name.to_owned(),
                (View::Wireless, "") => {
                    format!("{name} {}", if mesh { "null" } else { "undefined" })
                }
                _ => format!("{name} {ssid}"),
            };
            // A runtime ifname can also be an explicitly configured device.
            // Never create two independent cursors for the same counters.
            endpoints.retain(|e| e.name != name);
            endpoints.push(Endpoint {
                name: name.to_owned(),
                title,
                radio: true,
            });
        }
    }
    endpoints
}

pub(crate) fn read(bus: &mut impl Call, session: &Session, view: View) -> Vec<Endpoint> {
    let (devices, network) = if view == View::Bandwidth {
        (
            fetch(bus, session, "luci-rpc", "getNetworkDevices"),
            config(bus, session, "network"),
        )
    } else {
        (Json::Null, Json::Null)
    };
    let (radios, wifi) = if feature(&fetch(bus, session, "luci", "getFeatures"), "wifi") {
        (
            fetch(bus, session, "luci-rpc", "getWirelessDevices"),
            config(bus, session, "wireless"),
        )
    } else {
        (Json::Null, Json::Null)
    };
    project(view, &devices, &network, &radios, &wifi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;
    #[test]
    fn ignore_prefixes_are_anchored_and_numeric() {
        for name in ["lo", "ifb7.2", "gre10", "mon.wlan1", "ip6tnl0"] {
            assert!(ignored(name))
        }
        for name in [
            "lo0",
            "localhost",
            "ifbox",
            "ath2",
            "br-lan",
            "bridge0",
            "wlan",
        ] {
            assert!(!ignored(name))
        }
        assert!(wireless("radio0.network2"));
        assert!(!wireless("lan.network"));
    }
    #[test]
    fn radio_visibility_and_ordinal_are_not_link_state() {
        let radios=parse(r#"{"r":{"interfaces":[{"section":"@wifi-iface[1]","ifname":"phy0-ap1","config":{"ssid":"running"}}]}}"#).unwrap();
        let wifi=parse(r#"{"r":{".type":"wifi-device"},"b":{".type":"wifi-iface",".index":2,"device":"r","ssid":"saved",".anonymous":true},"a":{".type":"wifi-iface",".index":1,"device":"r","disabled":"1"},"c":{".type":"wifi-iface",".index":3,"device":"r","mode":"mesh"}}"#).unwrap();
        let devs = parse(
            r#"{"phy0-ap1":{"wireless":true,"flags":{"up":true}},"lan":{"flags":{"up":false}}}"#,
        )
        .unwrap();
        let active = project(View::Bandwidth, &devs, &Json::Null, &radios, &wifi);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].title, "phy0-ap1 running");
        let all = project(View::Wireless, &devs, &Json::Null, &radios, &wifi);
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].title, "r.network3 null");
    }
}
