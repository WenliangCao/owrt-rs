//! Data and document shell behind the console views (home, hardware, radio,
//! clients, topology and timeline). The browser draws all six from one
//! snapshot, so changing the view costs the router nothing. ubus data is read
//! under the user's session; the few kernel counters without a ubus method are
//! read directly, and only for a session that may already read `system info`.

mod events;
pub(crate) mod history;
mod kernel;
mod latency;
mod octets;

use super::{
    Call, Json, Network, Page, Session, config, escape, fetch, field, leases, members, num, ports,
    rows, strings, traffic,
};
use crate::bus::{object, string};
use crate::cgi::{Response, Status};

/// Views drawn by the browser.
const VIEWS: [&str; 6] = [
    "home", "hardware", "radio", "clients", "topology", "timeline",
];

pub(crate) fn view(name: Option<&str>) -> &'static str {
    match name {
        Some("peers") => "topology",
        Some(name) => VIEWS.into_iter().find(|v| *v == name).unwrap_or("home"),
        None => "home",
    }
}

fn int(value: Option<i64>) -> Json {
    value.map_or(Json::Null, Json::Int)
}

fn copy(value: &Json, key: &str) -> Json {
    value.get(key).cloned().unwrap_or(Json::Null)
}

fn list<'a>(items: impl IntoIterator<Item = &'a str>) -> Json {
    Json::Array(items.into_iter().map(string).collect())
}

/// Counters and link state of one device, in the order the browser expects.
/// Hardware byte counters replace those of the network stack where they exist.
fn device(data: &Json, counted: Option<(i64, i64)>) -> Json {
    let stats = data.get("stats").unwrap_or(&Json::Null);
    let link = data.get("link").unwrap_or(&Json::Null);
    Json::Array(vec![
        counted.map_or_else(|| copy(stats, "rx_bytes"), |(rx, _)| Json::Int(rx)),
        counted.map_or_else(|| copy(stats, "tx_bytes"), |(_, tx)| Json::Int(tx)),
        copy(stats, "rx_errors"),
        copy(stats, "tx_errors"),
        copy(stats, "rx_dropped"),
        copy(stats, "tx_dropped"),
        copy(link, "carrier"),
        int(num(link, "speed").filter(|n| *n > 0)),
        copy(link, "duplex"),
        // A fallback to stack counters and the return to the MAC are both
        // discontinuities, even if the new counter happens to be larger.
        string(if counted.is_some() { "mac" } else { "stack" }),
    ])
}

// Both dies occupy one window. An unreadable channel is not evidence of an off LED.
fn indicator(leds: &Json) -> Json {
    let brightness = |name| num(leds.get(name)?, "brightness");
    match (brightness("blue:status"), brightness("yellow:status")) {
        (Some(1..), _) => string("blue"),
        (_, Some(1..)) => string("yellow"),
        (Some(0), Some(0)) => string("off"),
        _ => Json::Null,
    }
}

fn station(dev: &str, row: &Json) -> Json {
    let rx = row.get("rx").unwrap_or(&Json::Null);
    let tx = row.get("tx").unwrap_or(&Json::Null);
    let mode = ["eht", "he", "vht", "ht"]
        .into_iter()
        .find(|key| {
            [rx, tx]
                .iter()
                .any(|r| r.get(key) == Some(&Json::Bool(true)))
        })
        .unwrap_or_default();
    object([
        ("mac", string(field(row, "mac").to_ascii_lowercase())),
        ("dev", string(dev)),
        ("signal", copy(row, "signal")),
        ("noise", copy(row, "noise")),
        ("since", copy(row, "connected_time")),
        ("rx", copy(rx, "bytes")),
        ("tx", copy(tx, "bytes")),
        ("rx_rate", copy(rx, "rate")),
        ("tx_rate", copy(tx, "rate")),
        ("mode", string(mode)),
        ("nss", copy(tx, "nss")),
        ("mhz", copy(tx, "mhz")),
    ])
}

/// `iwinfo devices` would name the radios, but no stock ACL grants it.
fn stations<'a>(
    bus: &mut impl Call,
    s: &Session,
    radios: impl IntoIterator<Item = &'a str>,
) -> Json {
    let mut out = Vec::new();
    for dev in radios {
        let reply = s
            .invoke(bus, "iwinfo", "assoclist", [("device", string(dev))])
            .unwrap_or(Json::Null);
        out.extend(rows(&reply, "results").iter().map(|row| station(dev, row)));
    }
    Json::Array(out)
}

/// Radio facts only: this reply also carries the network key, which must not
/// leave the router through a status view.
fn radios(bus: &mut impl Call, s: &Session) -> Json {
    let data = fetch(bus, s, "luci-rpc", "getWirelessDevices");
    let mut out = Vec::new();
    for (radio, state) in members(&data) {
        let settings = state.get("config").unwrap_or(&Json::Null);
        for iface in rows(state, "interfaces") {
            let info = iface.get("iwinfo").unwrap_or(&Json::Null);
            let config = iface.get("config").unwrap_or(&Json::Null);
            let ssid = match field(info, "ssid") {
                "" => field(config, "ssid"),
                ssid => ssid,
            };
            out.push(object([
                ("radio", string(radio)),
                ("up", copy(state, "up")),
                ("dev", string(field(iface, "ifname"))),
                ("ssid", string(ssid)),
                ("mode", string(field(config, "mode"))),
                ("band", string(field(settings, "band"))),
                ("htmode", string(field(settings, "htmode"))),
                ("channel", copy(info, "channel")),
                ("frequency", copy(info, "frequency")),
                ("txpower", copy(info, "txpower")),
                ("noise", copy(info, "noise")),
                (
                    "chip",
                    string(field(info.get("hardware").unwrap_or(&Json::Null), "name")),
                ),
            ]));
        }
    }
    Json::Array(out)
}

fn cidrs(state: &Json, key: &str) -> Vec<Json> {
    rows(state, key)
        .iter()
        .map(|entry| {
            string(format!(
                "{}/{}",
                field(entry, "address"),
                num(entry, "mask").unwrap_or_default()
            ))
        })
        .collect()
}

fn interfaces(net: &Network, zones: &[(String, String)]) -> Json {
    let mut out = Vec::new();
    for (name, state) in net.states().filter(|(name, _)| *name != "loopback") {
        let gateway = |target: &str| {
            rows(state, "route")
                .iter()
                .find(|r| field(r, "target") == target && traffic::default_route(r))
                .map_or("", |r| field(r, "nexthop"))
        };
        let mut v6 = cidrs(state, "ipv6-address");
        for entry in rows(state, "ipv6-prefix-assignment") {
            if let Some(local) = entry.get("local-address") {
                v6.push(string(format!(
                    "{}/{}",
                    field(local, "address"),
                    num(local, "mask").unwrap_or_default()
                )));
            }
        }
        let zone = zones
            .iter()
            .find(|(iface, _)| iface == name)
            .map_or("", |(_, zone)| zone);
        out.push(object([
            ("name", string(name)),
            ("up", copy(state, "up")),
            ("proto", string(field(state, "proto"))),
            ("dev", string(field(state, "l3_device"))),
            ("base", string(field(state, "device"))),
            // Point-to-point routes can omit the next hop.
            (
                "main",
                Json::Bool(rows(state, "route").iter().any(traffic::default_route)),
            ),
            ("uptime", copy(state, "uptime")),
            ("ip4", Json::Array(cidrs(state, "ipv4-address"))),
            ("ip6", Json::Array(v6)),
            ("prefix", Json::Array(cidrs(state, "ipv6-prefix"))),
            ("gw4", string(gateway("0.0.0.0"))),
            ("gw6", string(gateway("::"))),
            ("dns", list(strings(state, "dns-server"))),
            ("zone", string(zone)),
        ]));
    }
    Json::Array(out)
}

/// Interface to firewall zone, as configured.
fn zones(firewall: &Json) -> Vec<(String, String)> {
    members(firewall)
        .iter()
        .filter(|(_, section)| field(section, ".type") == "zone")
        .flat_map(|(_, section)| {
            strings(section, "network")
                .into_iter()
                .map(|iface| (iface.to_owned(), field(section, "name").to_owned()))
        })
        .collect()
}

fn full(
    bus: &mut impl Call,
    s: &Session,
    board: &Json,
    net: &Network,
    uplink: traffic::Snapshot,
    writable: bool,
) -> Vec<(String, Json)> {
    let release = board.get("release").unwrap_or(&Json::Null);
    let firewall = config(bus, s, "firewall");
    let ports = ports::summary(bus, s, net)
        .into_iter()
        .map(|port| {
            object([
                ("name", string(&port.name)),
                ("networks", list(port.networks.iter().map(String::as_str))),
                ("zones", list(port.zones.iter().map(String::as_str))),
            ])
        })
        .collect();
    let scope = match uplink.scope {
        traffic::Scope::Wan => "wan",
        traffic::Scope::Ports => "ports",
        traffic::Scope::None => "none",
    };
    let bridged = s.permits(bus, "luci-rpc", "getHostHints");
    [
        ("host", copy(board, "hostname")),
        ("model", copy(board, "model")),
        ("soc", copy(board, "system")),
        ("kernel", copy(board, "kernel")),
        ("board", copy(board, "board_name")),
        ("indicator", indicator(&fetch(bus, s, "luci", "getLEDs"))),
        ("release", copy(release, "description")),
        ("target", copy(release, "target")),
        ("ports", Json::Array(ports)),
        ("scope", string(scope)),
        (
            "uplink",
            list(uplink.counters.iter().map(|c| c.device.as_str())),
        ),
        ("interfaces", interfaces(net, &zones(&firewall))),
        ("radios", radios(bus, s)),
        ("hosts", leases::hosts(bus, s, net, writable)),
        (
            "fdb",
            if bridged {
                kernel::forwarding()
            } else {
                Json::Null
            },
        ),
    ]
    .map(|(key, value)| (key.to_owned(), value))
    .into()
}

fn snapshot(
    bus: &mut crate::bus::Bus,
    s: &Session,
    board: &Json,
    complete: bool,
    writable: bool,
) -> Json {
    let info = fetch(bus, s, "system", "info");
    let net = if complete {
        Network::read(bus, s)
    } else {
        Network::devices_only(bus, s)
    };
    let radios = net
        .physical_names()
        .filter(|name| net.device(name).get("wireless") == Some(&Json::Bool(true)));
    let mut hardware = octets::Counters::open().ok();
    let mut macs = std::collections::BTreeMap::new();
    let devices = net
        .physical_names()
        .filter(|name| *name != "lo")
        .map(|name| {
            let counted = hardware.as_mut().and_then(|h| h.read(name));
            if complete && let Some(pair) = counted {
                macs.insert(name, pair);
            }
            (name.to_owned(), device(net.device(name), counted))
        })
        .collect();
    let devices = Json::Object(devices);
    let mut out = Vec::new();
    if s.permits(bus, "system", "info") {
        out.extend(kernel::read());
        if let Some(at) = kernel::uptime_ms() {
            out.push(("at".into(), Json::Int(at)));
            // system.info.localtime may already include the router's UTC offset.
            // Supply an absolute instant alongside uptime for browser-local axes.
            if let Ok(elapsed) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            {
                out.push(("unix_ms".into(), Json::Int(elapsed.as_millis() as i64)));
            }
            if s.permits(bus, "network.interface", "dump")
                && let Some(window) = history::read(&devices, at, complete)
            {
                out.push(("wan_history".into(), window));
            }
        }
    }
    out.extend(
        [
            ("time", copy(&info, "localtime")),
            ("uptime", copy(&info, "uptime")),
            ("load", copy(&info, "load")),
            ("memory", copy(&info, "memory")),
            ("root", copy(&info, "root")),
            ("tmp", copy(&info, "tmp")),
            ("devices", devices),
            ("stations", stations(bus, s, radios)),
        ]
        .map(|(key, value)| (key.to_owned(), value)),
    );
    if complete {
        out.extend(full(
            bus,
            s,
            board,
            &net,
            traffic::collect(&net, &macs),
            writable,
        ));
        out.push((
            "radio_actions".into(),
            crate::system::wireless::overview::actions(bus, s),
        ));
    }
    Json::Object(out)
}

/// The read-only JSON projections behind the views.
pub(crate) fn data(
    kind: &str,
    bus: &mut crate::bus::Bus,
    s: &Session,
    board: &Json,
    diagnose: bool,
    writable: bool,
) -> Result<Response, Status> {
    let board = if s.permits(bus, "system", "board") {
        board
    } else {
        &Json::Null
    };
    let value = match kind {
        "live" => snapshot(bus, s, board, false, writable),
        "full" => snapshot(bus, s, board, true, writable),
        "events" if s.permits(bus, "log", "read") => events::read()?,
        "latency" if diagnose => latency::measure(&uplink_gateway(bus, s)),
        "events" | "latency" => return Err(Status::Forbidden),
        _ => return Err(Status::Bad),
    };
    Ok(Response::json(value.to_bytes()))
}

fn uplink_gateway(bus: &mut impl Call, s: &Session) -> String {
    let net = Network::links(bus, s);
    net.states()
        .flat_map(|(_, state)| rows(state, "route"))
        .find(|r| field(r, "target") == "0.0.0.0" && traffic::default_route(r))
        .map_or(String::new(), |r| field(r, "nexthop").to_owned())
}

/// The page around the browser-drawn views, with a first snapshot inside so
/// that the first paint already shows data.
pub(crate) fn shell(
    page: &Page<'_>,
    bus: &mut crate::bus::Bus,
    s: &Session,
    board: &Json,
    view: &str,
    diagnose: bool,
    writable: bool,
) -> String {
    let board = if s.permits(bus, "system", "board") {
        board
    } else {
        &Json::Null
    };
    // Inside <script> only "<" can end or change the element.
    let state = snapshot(bus, s, board, true, writable)
        .to_compact()
        .replace('<', "\\u003c");
    let log = s.permits(bus, "log", "read");
    format!(
        r#"<h2 name="content" class="hl-sr-only">{}</h2><div id="view" data-deck="{}" data-token="{}"{}{}><noscript><p class="alert-message warning">{}</p></noscript></div><script type="application/json" id="deck-state">{state}</script>"#,
        page.t("Status"),
        escape(view),
        escape(&s.token),
        if diagnose { " data-latency" } else { "" },
        if log { " data-events" } else { "" },
        page.t("JavaScript required!"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::json::parse;

    #[test]
    fn point_to_point_routes_keep_their_port_without_a_next_hop() {
        let net = Network::reported(parse(r#"{"interface":[{"interface":"wan","device":"wan","l3_device":"pppoe-wan","route":[{"target":"0.0.0.0","mask":0,"table":42,"nexthop":"192.0.2.1"},{"target":"0.0.0.0","mask":0}]}]}"#).unwrap());
        let rows = interfaces(&net, &[]);
        let wan = &rows.as_array().unwrap()[0];
        assert_eq!(wan.get("main"), Some(&Json::Bool(true)));
        assert_eq!(field(wan, "base"), "wan");
        assert_eq!(field(wan, "dev"), "pppoe-wan");
        assert_eq!(field(wan, "gw4"), "");
    }

    #[test]
    fn front_indicator_ignores_other_lights_and_missing_channels() {
        for (leds, expected) in [
            (r#"{"blue:status":{"brightness":255}}"#, string("blue")),
            (r#"{"yellow:status":{"brightness":1}}"#, string("yellow")),
            (
                r#"{"blue:status":{"brightness":0},"yellow:status":{"brightness":0}}"#,
                string("off"),
            ),
            (
                r#"{"blue:status":{"brightness":0},"blue:wan":{"brightness":1}}"#,
                Json::Null,
            ),
        ] {
            assert_eq!(indicator(&parse(leds).unwrap()), expected);
        }
    }

    #[test]
    fn addresses_select_a_console_view_only() {
        for (name, expected) in [
            (None, "home"),
            (Some("details"), "home"),
            (Some("peers"), "topology"),
            (Some("hardware"), "hardware"),
            (Some("\"><script>"), "home"),
        ] {
            assert_eq!(view(name), expected);
        }
    }

    struct Radios;
    impl Call for Radios {
        fn call(&mut self, object: &str, method: &str, _: Json) -> crate::bus::Rpc<Json> {
            Ok(match (object, method) {
                ("session", "access") => parse(r#"{"access":true}"#).unwrap(),
                ("luci-rpc", "getWirelessDevices") => parse(
                    r#"{"radio1":{"up":true,"config":{"band":"5g","htmode":"HE80"},"interfaces":[{"ifname":"phy1-ap0","config":{"mode":"ap","ssid":"home","key":"private-key","encryption":"sae"},"iwinfo":{"channel":48,"noise":-92}}]}}"#,
                )
                .unwrap(),
                ("iwinfo", "assoclist") => parse(
                    r#"{"results":[{"mac":"AA:BB:CC:00:00:01","signal":-46,"connected_time":9,"rx":{"bytes":10,"rate":6000,"he":true},"tx":{"bytes":20,"rate":1200900,"mhz":80,"nss":2}}]}"#,
                )
                .unwrap(),
                _ => return Err(owrt_ubus::status::NOT_FOUND),
            })
        }
    }

    fn session() -> Session {
        Session {
            id: "0123456789abcdef0123456789abcdef".into(),
            token: String::new(),
            acl: Json::Null,
        }
    }

    #[test]
    fn a_status_snapshot_never_carries_the_wireless_key() {
        let text = radios(&mut Radios, &session()).to_compact();
        assert!(text.contains(r#""ssid":"home""#) && text.contains(r#""channel":48"#));
        assert!(!text.contains("private-key"));
    }

    #[test]
    fn stations_keep_their_radio_and_both_directions() {
        let list = stations(&mut Radios, &session(), ["phy1-ap0"]);
        let one = &list.as_array().unwrap()[0];
        assert_eq!(field(one, "mac"), "aa:bb:cc:00:00:01");
        assert_eq!(field(one, "dev"), "phy1-ap0");
        assert_eq!(field(one, "mode"), "he");
        assert_eq!((num(one, "rx"), num(one, "tx")), (Some(10), Some(20)));
    }
}
