//! Host and musl tests exercise the production planner and consumption
//! boundary. The independent stock-script oracle lives in tools/wan-events.

use super::{dynamic::Plugin, v6::Knob, *};
use owrt_ubus::blob::{fields, Field, MsgType};

const DEVICE: Device<'_> = Device("fixture0");
const ADDR: &str = "2001:db8:1::a/64,600,1200,0,0";
const PD: &str = "2001:db8:2::/56,1200,2400,600,1800";

fn env(pairs: &[(&str, &str)]) -> Env {
    Env::admit(
        [("INTERFACE", "wan"), ("ip", "192.0.2.2")]
            .into_iter()
            .chain(pairs.iter().copied())
            .map(|(k, v)| (k.into(), v.into())),
    )
    .unwrap()
}

fn find<'a>(payload: &'a [u8], name: &str) -> Option<Field<'a>> {
    fields(payload).find(|f| f.name == name)
}

fn text<'a>(payload: &'a [u8], name: &str) -> Option<&'a str> {
    find(payload, name)?.as_str()
}

fn array<'a>(payload: &'a [u8], name: &str) -> impl Iterator<Item = Field<'a>> {
    find(payload, name).into_iter().flat_map(|f| f.children())
}

#[derive(Default)]
struct Log {
    steps: Vec<&'static str>,
    messages: Vec<Vec<u8>>,
    plugins: u32,
    hop: Option<u32>,
}

impl Effects for Log {
    fn publish(&mut self, call: Call, b: BlobBuf) {
        self.steps.push(match call {
            Call::Notify => {
                if find(b.payload(), "link-up").unwrap().as_bool().unwrap() {
                    "up"
                } else {
                    "down"
                }
            }
            Call::Dynamic => "dynamic",
        });
        self.messages.push(b.payload().to_vec());
    }

    fn hop_limit(&mut self, _: Device<'_>) -> Option<u32> {
        self.steps.push("read");
        self.hop
    }

    fn write(&mut self, device: Device<'_>, knob: Knob, n: u32) {
        assert_eq!(device.0, DEVICE.0);
        assert!(n > 0);
        self.steps.push(knob.path().1);
    }

    fn available(&mut self, plugin: Plugin) -> bool {
        assert_eq!(self.steps.last(), Some(&"up"));
        let mask = match plugin {
            Plugin::Map => 1,
            Plugin::Nat46 => 2,
            Plugin::Dslite => 4,
            Plugin::Clat => 8,
        };
        self.plugins & mask != 0
    }

    fn zone(&mut self, _: &str) -> String {
        self.steps.push("zone");
        "inferred".into()
    }

    fn deprecated(&mut self) {
        self.steps.push("deprecated");
    }
}

fn run(dev: Option<Device<'_>>, event: &str, pairs: &[(&str, &str)]) -> Log {
    let mut trace = Log::default();
    Plan::prepare(dev, event, &env(pairs))
        .unwrap()
        .commit(&mut trace);
    trace
}

#[test]
fn action_guards_are_not_payload_deduplication() {
    for flags in 0..16 {
        let pairs = [
            ("ADDRESSES", ADDR),
            ("RA_ADDRESSES", ADDR),
            ("PREFIXES", PD),
            ("USERPREFIX", "2001:db8:1::/60"),
        ];
        let selected: Vec<_> = pairs
            .into_iter()
            .enumerate()
            .filter_map(|(i, pair)| (flags & (1 << i) != 0).then_some(pair))
            .collect();
        for action in [
            "started",
            "stopped",
            "unbound",
            "bound",
            "rebound",
            "informed",
            "updated",
            "ra-updated",
            "unknown",
        ] {
            let expected: &[&str] = match action {
                "started" | "stopped" | "unbound" => &["down"],
                "bound" => &["down", "up"],
                "unknown" => &[],
                "ra-updated" if flags == 0 => &[],
                _ => &["up"],
            };
            let mut trace = Log::default();
            let e = env(&selected);
            for _ in 0..2 {
                Plan::prepare(Some(DEVICE), action, &e)
                    .unwrap()
                    .commit(&mut trace);
            }
            assert_eq!(trace.steps, expected.repeat(2));
            let (a, b) = trace.messages.split_at(expected.len());
            assert_eq!(a, b);
        }
    }
    for action in ["nak", "leasefail", "unknown"] {
        assert!(run(None, action, &[]).steps.is_empty());
    }
    assert_eq!(run(None, "deconfig", &[]).steps, ["down"]);
}

#[test]
fn v4_every_prefix_and_first_differing_bit() {
    let ip = 0xc000_0202u32;
    for bits in 0..=32 {
        for common in 0..=32 {
            let gateway = std::net::Ipv4Addr::from(if common == 32 {
                ip
            } else {
                ip ^ (1u32 << (31 - common))
            })
            .to_string();
            let trace = run(
                None,
                "renew",
                &[
                    ("mask", &bits.to_string()),
                    ("router", &gateway),
                    ("CUSTOMROUTES", "198.51.100.0/24"),
                ],
            );
            let rows: Vec<_> = array(&trace.messages[0], "routes").collect();
            let extra = usize::from(bits > common);
            assert_eq!(rows.len(), 2 + extra);
            if extra != 0 {
                assert_eq!(text(rows[0].data, "target"), Some(gateway.as_str()));
                assert_eq!(text(rows[0].data, "gateway"), None);
            }
            assert_eq!(text(rows[extra].data, "target"), Some("0.0.0.0"));
            assert_eq!(text(rows[extra + 1].data, "target"), Some("198.51.100.0"));
            assert!(rows
                .iter()
                .all(|r| text(r.data, "source") == Some("192.0.2.2")));
        }
    }
}

#[test]
fn classless_caps_are_independent_and_legacy_time_is_conditional() {
    let pair = "198.51.100.0/24 192.0.2.1 ";
    for n in [0, 1, 127, 128, 129] {
        let routes = pair.repeat(n) + "203.0.113.0/24";
        let trace = run(
            None,
            "bound",
            &[
                ("staticroutes", &routes),
                ("msstaticroutes", &routes),
                ("timesvr", "192.0.2.13"),
                ("lease", "4294967295"),
                ("timezone", "-1"),
            ],
        );
        assert_eq!(trace.steps, ["deprecated", "up"]);
        assert_eq!(array(&trace.messages[0], "routes").count(), n.min(128) * 2);
        let data = find(&trace.messages[0], "data").unwrap().data;
        assert_eq!(text(data, "timeserver"), Some("192.0.2.13"));
        assert_eq!(find(data, "leasetime").unwrap().ty, MsgType::Int64 as u32);
        assert_eq!(find(data, "timezone").unwrap().ty, MsgType::Int32 as u32);
    }
    let trace = run(
        None,
        "bound",
        &[
            ("timesvr", "old"),
            ("timesrv", "new"),
            ("ip6rd", "0 32 2001:db8:: 198.51.100.4 198.51.100.5"),
            ("ZONE6RD", "six"),
        ],
    );
    assert_eq!(trace.steps, ["up", "dynamic"]);
    assert_eq!(text(&trace.messages[1], "peeraddr"), Some("198.51.100.4"));
    assert_eq!(text(&trace.messages[1], "zone"), Some("six"));
}

#[test]
fn merge_uses_the_original_text_and_keeps_dhcp_repeats() {
    let trace = run(
        Some(DEVICE),
        "updated",
        &[
            (
                "PREFIXES",
                &format!("{PD},class=6f4111f4,excluded=2001:db8:2:1::/64 {PD},class=000000ff"),
            ),
            ("ADDRESSES", &format!("{ADDR} {ADDR}")),
            (
                "RA_ADDRESSES",
                "2001:db8:1::a/48,1,2 2001:0db8:1::a/64,3,4 2001:0db8:1::a/64,5,6",
            ),
            ("RDNSS", "2001:db8::1 2001:db8::1"),
            ("RA_DNS", "2001:db8::1 2001:db8::2 2001:db8::2"),
        ],
    );
    let msg = &trace.messages[0];
    assert_eq!(
        array(msg, "ip6prefix")
            .map(|f| f.as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            format!("{PD},excluded=2001:db8:2:1::/64"),
            format!("{PD},class=000000ff")
        ]
    );
    assert_eq!(
        array(msg, "ip6addr")
            .map(|f| find(f.data, "valid").unwrap().as_u32().unwrap())
            .collect::<Vec<_>>(),
        [1200, 1200, 4]
    );
    assert_eq!(
        array(msg, "dns")
            .map(|f| f.as_str().unwrap())
            .collect::<Vec<_>>(),
        ["2001:db8::1", "2001:db8::1", "2001:db8::2"]
    );
}

#[test]
fn ordered_source_projection_matches_pairwise_definition() {
    let choices = [
        ("::/0", ""),
        ("::/0", "fe80::1"),
        ("2001:db8:2::/64", ""),
        ("2001:db8:2::/64", "fe80::2"),
    ];
    for code in 0..256 {
        let rs: Vec<_> = (0..4).map(|i| choices[(code >> (2 * i)) & 3]).collect();
        let routes = rs
            .iter()
            .map(|(d, g)| format!("{d},{g},0,7"))
            .collect::<Vec<_>>()
            .join(" ");
        for unfiltered in [false, true] {
            for sources in [
                &[][..],
                &["2001:db8:2::/56"][..],
                &["2001:db8:2::/56", "2001:db8:1::a/64"][..],
            ] {
                let trace = run(
                    Some(DEVICE),
                    "updated",
                    &[
                        ("RA_ROUTES", &routes),
                        ("PREFIXES", if sources.is_empty() { "" } else { PD }),
                        ("ADDRESSES", if sources.len() == 2 { ADDR } else { "" }),
                        ("USERPREFIX", "2001:db8:3::/56"),
                        ("NOSOURCEFILTER", if unfiltered { "1" } else { "0" }),
                    ],
                );
                let mut expected = Vec::new();
                for &(dst, via) in &rs {
                    if unfiltered || rs.contains(&(dst, "")) {
                        expected.push((dst.to_owned(), via, ""));
                    } else {
                        expected.extend(sources.iter().map(|s| (dst.to_owned(), via, *s)));
                    }
                }
                let actual = array(&trace.messages[0], "routes6")
                    .map(|f| {
                        let field = |key| text(f.data, key).unwrap_or_default();
                        (
                            format!("{}/{}", field("target"), field("netmask")),
                            field("gateway"),
                            field("source"),
                        )
                    })
                    .collect::<Vec<_>>();
                assert_eq!(actual, expected);
            }
        }
    }
}

#[test]
fn zero_pd_can_seed_a_fake_route_and_extension_is_textual() {
    let trace = run(
        Some(DEVICE),
        "bound",
        &[
            ("ADDRESSES", ADDR),
            ("PREFIXES", "2001:db8::/56,0,0,0,0"),
            ("FAKE_ROUTES", "1"),
            ("SERVER", "fe80::1"),
        ],
    );
    assert_eq!(
        array(&trace.messages[1], "routes6")
            .map(|f| find(f.data, "valid").unwrap().as_u32())
            .collect::<Vec<_>>(),
        [Some(0), Some(0)]
    );
    let trace = run(
        Some(DEVICE),
        "updated",
        &[
            ("ADDRESSES", "2001:db8:10::1/64,2,3"),
            ("EXTENDPREFIX", "1"),
            (
                "RA_ROUTES",
                "2001:db8:1::/64,,1,0 2001:db8:1::/64,fe80::2,3,4",
            ),
        ],
    );
    let rows: Vec<_> = array(&trace.messages[0], "routes6").collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(text(rows[0].data, "source"), Some("2001:db8:10::1/64"));
}

#[test]
fn extension_arms_the_next_not_the_current_address() {
    // Reference machine: a destructive shell list, checked for emptiness
    // before each address removes matching direct routes. Include repeats,
    // a permanent row, and an RA DNS veto. Never infer a zero lifetime
    // from the address which happened to remove the final row.
    for mask in 0..8 {
        for sequence in 0..16 {
            for veto in [false, true] {
                let mut live: Vec<_> = (0..3).filter(|i| mask & (1 << i) != 0).collect();
                let mut original = live
                    .iter()
                    .map(|n| {
                        let bits = if *n == 2 { 56 } else { 64 };
                        format!("2001:db8:{n}::/{bits},,10,7")
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut want = None;
                let mut addresses = Vec::new();
                for i in 0..4 {
                    let n = (sequence >> i) & 1;
                    let valid = 100 + i;
                    addresses.push(format!("2001:db8:{n}::1/64,10,{valid}"));
                    if live.is_empty() && !veto {
                        want.get_or_insert(valid);
                    }
                    live.retain(|row| *row != n);
                }
                // A delivered direct duplicate is removed along with the first.
                if mask & 1 != 0 {
                    original.push_str(" 2001:db8:0::/64,,11,8");
                    if live.contains(&0) {
                        live.push(0);
                    }
                }
                let trace = run(
                    Some(DEVICE),
                    "updated",
                    &[
                        ("ADDRESSES", &addresses.join(" ")),
                        ("RA_ROUTES", &original),
                        ("RA_DNS", if veto { "2001:db8::1" } else { "" }),
                        ("EXTENDPREFIX", "1"),
                        ("FAKE_ROUTES", "1"),
                        ("NOSOURCEFILTER", "1"),
                        ("SERVER", "fe80::1"),
                    ],
                );
                let rows: Vec<_> = array(&trace.messages[0], "routes6").collect();
                assert_eq!(rows.len(), live.len() + usize::from(want.is_some()));
                let actual = rows
                    .iter()
                    .find(|r| text(r.data, "gateway") == Some("fe80::1"))
                    .and_then(|r| find(r.data, "valid"))
                    .and_then(|f| f.as_u32());
                assert_eq!(actual, want);
            }
        }
    }
}

#[test]
fn nd_guard_order_and_no_retrospective_fallback() {
    for old in [None, Some(63), Some(64), Some(65)] {
        for mtu in [0, 1279, 1280, 1500] {
            let mut trace = Log {
                hop: old,
                ..Log::default()
            };
            let e = env(&[
                ("RA_HOPLIMIT", "64"),
                ("RA_MTU", &mtu.to_string()),
                ("RA_REACHABLE", "0"),
                ("RA_RETRANSMIT", "1"),
            ]);
            Plan::prepare(Some(DEVICE), "bound", &e)
                .unwrap()
                .commit(&mut trace);
            let mut expected = vec!["down", "read"];
            if old == Some(63) {
                expected.push("hop_limit");
            }
            if mtu >= 1280 {
                expected.push("mtu");
            }
            expected.extend(["retrans_time_ms", "up"]);
            assert_eq!(trace.steps, expected);
        }
    }
}

#[test]
fn dynamic_priority_with_all_handler_and_offer_subsets() {
    for flags in 0..4096u32 {
        let mut trace = Log {
            plugins: flags,
            ..Log::default()
        };
        let offered = |bit: u32| flags & (1 << bit) != 0;
        let enable = |bit| if offered(bit) { "0" } else { "1" };
        let rule = |bit| if offered(bit) { "rule" } else { "" };
        let e = env(&[
            ("MAPE", rule(4)),
            ("MAPT", rule(5)),
            ("LW4O6", rule(6)),
            ("AFTR", rule(7)),
            ("IFACE_MAP", enable(8)),
            ("IFACE_DSLITE", enable(9)),
            ("IFACE_464XLAT", enable(10)),
            ("DYNAMIC", enable(11)),
            ("ADDRESSES", ADDR),
            ("PREFIXES", PD),
        ]);
        Plan::prepare(Some(DEVICE), "informed", &e)
            .unwrap()
            .commit(&mut trace);
        let expected = [
            (0x11, 0x900, "map-e"),
            (0x23, 0x900, "map-t"),
            (0x41, 0x900, "lw4o6"),
            (0x84, 0xa00, "dslite"),
            (0x08, 0xc00, "464xlat"),
        ]
        .into_iter()
        .find(|&(need, forbid, _)| flags & need == need && flags & forbid == 0);
        if let Some((_, _, name)) = expected {
            assert_eq!(trace.steps, ["up", "zone", "dynamic"]);
            let msg = &trace.messages[1];
            assert_eq!(text(msg, "type").or_else(|| text(msg, "proto")), Some(name));
            assert_eq!(text(msg, "name"), Some("wan_4"));
            assert_eq!(text(msg, "zone"), Some("inferred"));
            if name == "lw4o6" {
                assert_eq!(text(msg, "_prefsig"), Some(" 2001:db8:2::/56"));
                assert_eq!(text(msg, "_addrsig"), Some(" 2001:db8:1::a/64"));
            }
        } else {
            assert_eq!(trace.steps, ["up"]);
        }
    }
}

#[test]
fn decline_the_whole_transaction_before_withdrawing() {
    for dev in [
        "",
        ".",
        "..",
        "default",
        "all",
        "invalid/name",
        "abcdefghijklmnop",
    ] {
        assert!(Device::parse(dev).is_none());
    }
    let lots = "2001:db8::/56,1,2 ".repeat(50);
    let gateways = "::/0,fe80::1,1,2 ".repeat(50);
    for &(k, v) in &[
        ("PREFIXES", "2001:db8::/129,1,2"),
        ("RA_MTU", "invalid"),
        ("ADDRESSES", "2001:db8::1/64,2,invalid"),
        ("RA_ROUTES", "::/0,fe80::2,3,"),
        ("IFACE_464XLAT_DELEGATE", "maybe"),
        ("DOMAINS", "*.test"),
    ] {
        assert!(Plan::prepare(Some(DEVICE), "bound", &env(&[(k, v)])).is_none());
    }
    assert!(Plan::prepare(
        Some(DEVICE),
        "bound",
        &env(&[("RA_ROUTES", &gateways), ("PREFIXES", &lots)])
    )
    .is_none());
    assert!(Plan::prepare(
        None,
        "bound",
        &env(&[("ip6rd", "0 129 2001:db8:: 192.0.2.1")])
    )
    .is_none());
    assert!(Env::admit([("x".into(), "x".repeat(MAX_BYTES).into())]).is_none());
    assert!(Env::admit([("x".into(), "x ".repeat(MAX_WORDS).into())]).is_none());
    assert!(Env::admit([("x".into(), "a".into()), ("x".into(), "b".into())]).is_none());
}
