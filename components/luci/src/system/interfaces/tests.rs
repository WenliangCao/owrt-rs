use super::super::check::interfaces::{list_address, prefix, subnet};
use sha2::{Digest, Sha256};
use std::net::Ipv4Addr;

fn bits(n: u8) -> u32 {
    if n == 0 { 0 } else { u32::MAX << (32 - n) }
}

#[test]
fn original_subnet_previews_with_invalid_prefixes_rejected() {
    let mut digest = Sha256::new();
    let mut n = 0;
    let mut feed = |ips: &[&str], list: bool, m: &str| {
        let shown = subnet(ips, m);
        let dynamic = list || ips.first().is_some_and(|ip| list_address(ip));
        let prefix = prefix(m).map_or_else(|| "-".to_owned(), |n| n.to_string());
        let mask = shown.mask.as_deref().unwrap_or("-");
        let broadcast = shown
            .broadcast
            .map_or_else(|| "-".to_owned(), |v| v.to_string());
        digest.update(format!(
            "{}|{prefix}|{mask}|{broadcast}\n",
            u8::from(dynamic)
        ));
        n += 1;
    };
    for a in [
        "10.5.23.77",
        "0.0.0.0",
        "255.255.255.255",
        "127.000.3.255",
        "198.51.100.128",
        "192.0.2.254",
        "999.1.2.3",
        "fd42::1",
    ] {
        for p in 0..=32 {
            let m = Ipv4Addr::from(bits(p));
            let cidr = format!("{a}/{p}");
            feed(&[a], false, &m.to_string());
            feed(&[&cidr], false, "");
            feed(&[&format!("{a}/{m}")], false, "");
            feed(&[&cidr, "172.16.4.1/24"], true, "");
            feed(&["172.16.4.1", &cidr], true, "");
        }
    }
    for octet in 0..=255 {
        feed(&["192.0.2.1"], false, &format!("255.255.{octet}.0"))
    }
    let masks = ["", "255.255.0.0", "mask"];
    for ip in [
        "",
        "192.0.2.1",
        "192.0.2.1/",
        "192.0.2.1/33",
        "192.0.2.1/1.5",
        "192.0.2.1/0.255.0.0",
        "192.0.2.1/24",
        "192.0.2.1/009",
    ] {
        for m in masks {
            feed(&[ip], false, m)
        }
    }
    for ips in [
        &[][..],
        &["192.0.2.1", "192.0.2.2"],
        &["192.0.2.1/24", "192.0.2.2/27"],
    ] {
        for m in masks {
            feed(ips, true, m)
        }
    }
    for i in 0..8 {
        for j in 0..=8 {
            let m = Ipv4Addr::new(255, bits(i).to_be_bytes()[0], bits(j).to_be_bytes()[0], 0);
            feed(&["198.51.100.9"], false, &m.to_string())
        }
    }
    assert_eq!(n, 1681);
    // H and V agree on all raw outputs. Replace only 56 lossy mask
    // conversions, 3 throwing /33s and 3 fractional preview results.
    assert_eq!(
        crate::staging::hex(&digest.finalize()),
        "ac78407960ad78b6303441564f7226571dbae5bf754fbb6c7befc45ec0437d30"
    );
}

#[test]
fn relays_do_not_advertise_server_only_options() {
    use super::super::check::interfaces::pool_visible;
    for master in ["1", "0"] {
        for mode in ["", "hybrid", "relay", "server"] {
            for dns_empty in [true, false] {
                let is_server = mode == "server" || mode == "hybrid" && master == "0";
                let show = |key| {
                    pool_visible(
                        key,
                        |k| match k {
                            "master" => Some(master),
                            "ra" | "ndp" | "dhcpv6" => Some(mode),
                            "dhcpv6_pd" => Some("1"),
                            _ => None,
                        },
                        dns_empty,
                    )
                };
                assert_eq!(show("ra_flags"), is_server);
                assert_eq!(show("dns_service"), is_server && dns_empty);
                assert_eq!(
                    show("ndproxy_slave"),
                    master == "0" && matches!(mode, "relay" | "hybrid")
                );
                assert_eq!(show("dhcpv6_pd_min_len"), mode == "server");
                assert_eq!(show("ra_preference"), mode == "server");
            }
        }
    }
}
#[test]
fn pool_intervals_durations_and_limits() {
    use super::super::check::interfaces::pool_problem;
    for (key, ok, bad) in [
        ("ra_retranstime", "60000", "60001"),
        ("ra_mtu", "1280", "1279"),
        ("dhcpv6_pd_min_len", "64", "65"),
        ("ra_lifetime", "9000", "9001"),
        ("leasetime", "12h", "12hh"),
        ("leasetime", "infinite", "h"),
        ("limit", "0", "-1"),
        ("ipv6_only_preferred", "0", "299"),
        ("ra_hoplimit", "255", "256"),
    ] {
        assert_eq!(pool_problem(key, ok), None);
        assert!(pool_problem(key, bad).is_some());
    }
}

#[test]
fn chromium_bridge_table_two_columns_three_rows() {
    use super::super::check::device::Membership;
    // Each pair is the cell index and the action clicked. The oracle
    // includes the other rows: a PVID can move across VLANs, not ports.
    let actions=b"0-0u0*0t0*0t0u0-0*2t2u2*4u4t4*4t4*0u0t0*2-2*2u2*2u2*2t2-2-0-0-0*0*0t0*0t0-0u0u0-0-0*0u0u1u1*1*1-1*0u0t0u0-0-1*1-1t1u1u3-3-3t3-3-0u0*0u0u0t5*5*5*5*5t1t1u1-1*1-2-2u2u2*2*0*0-0t0-0*5*5t5-5t5-";
    let mut state = [
        Membership::UntaggedPrimary,
        Membership::Tagged,
        Membership::Absent,
        Membership::Tagged,
        Membership::Absent,
        Membership::Absent,
    ];
    let mut digest = Sha256::new();
    for pair in actions.as_chunks::<2>().0 {
        let cell = usize::from(pair[0] - b'0');
        let action = std::str::from_utf8(&pair[1..]).unwrap();
        let mode = state[cell].toggle(action);
        if mode.primary() {
            for (i, member) in state.iter_mut().enumerate() {
                if i != cell && i % 2 == cell % 2 && member.primary() {
                    *member = member.toggle("*");
                }
            }
        }
        state[cell] = mode;
        digest.update(state.map(Membership::key).join("|"));
        digest.update(b"\n");
    }
    assert_eq!(actions.len(), 2 * 94);
    assert_eq!(
        crate::staging::hex(&digest.finalize()),
        "c994c71fae04f5361e34f336b545e82f3389fab0ac1f7c58ae5c7ce41e0422e2"
    );
}

#[test]
fn poll_projects_only_consumed_fragments_and_keeps_authorization() {
    use super::{Call, Json, Page, Projection, Session, display, poll};
    use crate::{
        bus::{Rpc, object},
        config::Theme,
        i18n::Catalog,
    };
    use owrt_ubus::json::parse;

    struct Fixture {
        write: bool,
    }
    impl Call for Fixture {
        fn call(&mut self, name: &str, method: &str, args: Json) -> Rpc<Json> {
            assert_eq!(
                args.get("ubus_rpc_session").and_then(Json::as_str),
                Some("fixture")
            );
            let body = match (name, method) {
                ("session", "access") => {
                    let write = args.get("function").and_then(Json::as_str) == Some("write");
                    return Ok(object([("access", Json::Bool(!write || self.write))]));
                }
                ("uci", "get") => {
                    assert_eq!(args.get("config").and_then(Json::as_str), Some("network"));
                    r#"{"values":{"lab":{".name":"lab",".index":0,".type":"interface","proto":"static","comment":"not-for-refresh"}}}"#
                }
                ("luci-rpc", "getNetworkDevices") => "{}",
                ("network", "get_proto_handlers") => r#"{"static":{}}"#,
                ("network.interface", "dump") => {
                    r#"{"interface":[{"interface":"lab","up":true,"uptime":9,"ipv4-address":[{"address":"192.0.2.7","mask":24}],"route":[{"target":"::","mask":0},{"target":"0.0.0.0","mask":0,"table":11}]}]}"#
                }
                _ => panic!("unexpected status source"),
            };
            Ok(parse(body).unwrap())
        }
    }
    let s = Session {
        id: "fixture".into(),
        token: String::new(),
        acl: Json::Null,
    };
    let page = Page {
        requested_path: super::PATH,
        lang: &Catalog::read(String::new()),
        theme: Theme::Auto,
        host: "router",
        recovery: false,
    };
    let heading = display::heading(&page, "lab", Some("left&right"));
    assert!(heading.contains("left&amp;right") && heading.contains("<strong>lab</strong>"));
    for (writable, write) in [(true, true), (true, false), (false, true)] {
        let snapshot = |mode| {
            let response = poll(&page, &mut Fixture { write }, &s, writable, mode).unwrap();
            let text = std::str::from_utf8(&response.body).unwrap();
            assert!(!text.contains("not-for-refresh") && !text.contains("ifacebox-head"));
            let json = parse(text).unwrap();
            assert_eq!(json.to_bytes(), response.body);
            (json, response.body.len())
        };
        let (short, table_bytes) = snapshot(Projection::Table);
        let (full, editor_bytes) = snapshot(Projection::WithEditor);

        // The old summary added the unzoned heading inside the very
        // same JSON string. Count its escaped bytes, not the HTML length
        // or an extra pair of JSON quotes. No timing inference.
        let prefix = Json::Str(display::heading(&page, "lab", None));
        let previous_bytes = editor_bytes + prefix.to_bytes().len() - 2;
        assert!(table_bytes < editor_bytes && editor_bytes < previous_bytes);
        println!(
            "writable={writable} write={write}: old_model_B={previous_bytes} editor_B={editor_bytes} table_B={table_bytes}"
        );
        let table = short.get("lab").unwrap();
        let open = full.get("lab").unwrap();
        assert!(table.get("modal").is_none());
        assert!(
            open.get("modal")
                .and_then(Json::as_str)
                .unwrap()
                .contains("192.0.2.7/24")
        );
        let summary = table.get("summary").and_then(Json::as_str).unwrap();
        assert!(summary.starts_with(r#"<div class="ifacebox-body""#));
        assert!(summary.contains(r#"data-link-state="up""#));
        assert!(summary.contains("Upstream IPv6") && !summary.contains("Upstream IPv4"));
        assert!(
            table
                .get("info")
                .and_then(Json::as_str)
                .unwrap()
                .contains("192.0.2.7/24")
        );
        for key in ["summary", "info", "restart", "stop"] {
            assert_eq!(table.get(key), open.get(key));
        }
        for action in ["restart", "stop"] {
            assert_eq!(table.get(action), Some(&Json::Bool(writable && write)));
        }
    }
}

// luci-rpc reports a bridge as `"bridge": true` with its members under
// `ports` (seen on a 25.12 image: br-lan over eth1 and two AP netdevs).
// The interface box listed none of them while stock showed all three.
#[test]
fn bridge_members_come_from_luci_rpc_ports() {
    use super::{Call, Json, Rows, Session, devices, state::Live};
    use crate::bus::Rpc;
    use owrt_ubus::json::parse;

    struct Fixture;
    impl Call for Fixture {
        fn call(&mut self, name: &str, method: &str, _: Json) -> Rpc<Json> {
            let body = match (name, method) {
                ("luci-rpc", "getNetworkDevices") => {
                    r#"{"br-lan":{"name":"br-lan","bridge":true,"ports":["phy1-ap0","eth1","phy0-ap0","hwsim0","gone"],"devtype":"bridge"},
                        "eth1":{"name":"eth1","devtype":"ethernet"},
                        "phy0-ap0":{"name":"phy0-ap0","devtype":"wlan","wireless":true},
                        "phy1-ap0":{"name":"phy1-ap0","devtype":"wlan","wireless":true},
                        "hwsim0":{"name":"hwsim0"},
                        "eth9":{"name":"eth9","devtype":"ethernet"},
                        "lan9":{"name":"lan9","devtype":"dsa"}}"#
                }
                ("session", "access") => r#"{"access":true}"#,
                ("network", "get_proto_handlers") => r#"{"static":{}}"#,
                ("network.interface", "dump") => r#"{"interface":[]}"#,
                _ => panic!("unexpected {name}.{method}"),
            };
            Ok(parse(body).unwrap())
        }
    }
    let s = Session {
        id: "fixture".into(),
        token: String::new(),
        acl: Json::Null,
    };
    let live = Live::read(&mut Fixture, &s).unwrap();
    let cfg = Rows::new(
        parse(
            r#"{"v":{".name":"v",".index":0,".type":"bridge-vlan","device":"br-vl","vlan":"7","ports":["lan9:t","eth1"]},
                "off":{".name":"off",".index":1,".type":"bridge-vlan","device":"br-vl","vlan":"8","local":"0","ports":"eth8"},
                "old":{".name":"old",".index":2,".type":"interface","type":"bridge","ifname":"eth7 eth6"}}"#,
        )
        .unwrap(),
    )
    .unwrap();
    // Wired before wireless, natural order; ignored and absent netdevs drop.
    assert_eq!(
        devices::ports(&cfg, "br-lan", &live),
        ["eth1", "phy0-ap0", "phy1-ap0"]
    );
    assert_eq!(devices::ports(&cfg, "br-vl", &live), ["eth1", "lan9"]);
    assert!(devices::ports(&cfg, "eth1", &live).is_empty());
    for (name, port) in [
        ("eth1", true),
        ("phy1-ap0", true),
        ("lan9", true),
        ("eth7", true),
        ("eth8", false),
        ("eth9", false),
        ("hwsim0", false),
        ("br-lan", false),
    ] {
        assert_eq!(devices::bridge_port(&cfg, &live, name), port, "{name}");
    }
}
