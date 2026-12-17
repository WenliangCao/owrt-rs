use super::*;
use owrt_ubus::json::parse;

fn network(text: &str) -> Package {
    let mut ctx = owrt_uci::Context::new();
    let i = owrt_uci::parse::import(&mut ctx, &mut text.as_bytes(), Some("network"), None, true)
        .unwrap()
        .unwrap();
    ctx.root.remove(i)
}

#[test]
fn interfaces_are_sorted_deduplicated_and_only_follow_the_original_tunnels() {
    let dump = parse(
        r#"{"interface":[
         {"interface":"z","device":"tun","l3_device":"tun"},
         {"interface":"a","device":"other","l3_device":"tun"},
         {"interface":"v6","l3_device":"eth1"},
         {"interface":"v4","device":"eth0"}
    ]}"#,
    )
    .unwrap();
    let cfg = network(
        "config interface 'z'\n list peeraddr '192.0.2.7'\n list peeraddr '2001:db8::7'\nconfig interface 'a'\n option peeraddr '192.0.2.7 2001:db8::7'\nconfig interface 'v4'\n option peeraddr '198.51.100.1'\nconfig interface 'v6'\n",
    );
    let mut seen = Vec::new();
    let path = Path::trace(
        "198.51.100.6".parse().unwrap(),
        Some("198.51.100.7".parse().unwrap()),
        &dump,
        Some(&cfg),
        |addr, src| {
            seen.push((addr, src));
            Some(
                if src.is_some() {
                    "tun"
                } else if addr.is_ipv4() {
                    "eth0"
                } else {
                    "eth1"
                }
                .to_owned(),
            )
        },
    );
    assert!(path.complete);
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0].1.unwrap().to_string(), "198.51.100.7");
    assert_eq!(
        path.devices,
        ["eth0", "eth1", "tun"].map(str::to_owned).into()
    );
    assert_eq!(
        path.reply(String::new(), String::new(), true),
        parse(r#"["a","v4","v6","z"]"#).unwrap()
    );
}

#[test]
fn an_unmapped_underlay_or_unavailable_config_does_not_authorize_silence() {
    let dump = parse(r#"{"interface":[{"device":"tun","interface":"vpn"}]}"#).unwrap();
    let cfg = network("config interface 'vpn'\n option peeraddr '192.0.2.1'\n");
    for (pkg, next) in [(None, None), (Some(&cfg), None), (Some(&cfg), Some("eth0"))] {
        let path = Path::trace(
            "192.0.2.2".parse().unwrap(),
            Some("192.0.2.3".parse().unwrap()),
            &dump,
            pkg,
            |_, src| {
                if src.is_some() {
                    Some("tun".to_owned())
                } else {
                    next.map(str::to_owned)
                }
            },
        );
        assert!(path.interfaces.contains("vpn"));
        assert_eq!(path.reply(String::new(), String::new(), true), Json::Null);
    }
}

#[test]
fn legacy_result_quotes_untrusted_names_and_keeps_all_fields() {
    let reply = Path::default().reply("r\"".into(), "s\n".into(), false);
    assert_eq!(parse(&reply.to_compact()).unwrap(), reply);
    let Json::Object(fields) = reply else {
        panic!()
    };
    assert_eq!(fields.len(), 4);
    assert_eq!(fields[2].1, Json::Array(Vec::new()));
}

#[test]
fn peer_sets_are_bounded_before_resolution() {
    let names = ["vpn".to_owned()].into();
    let mut config = String::from("config interface vpn\n");
    for n in 1..=LIMIT + 1 {
        config.push_str(&format!("list peeraddr 192.0.2.{n}\n"));
    }
    assert!(peers(&network(&config), &names).is_none());
    assert!(resolve(["example.invalid/24".into()].into()).is_none());
}

#[test]
fn dynamic_networks_cannot_suppress_a_warning() {
    let dump=parse(r#"{"interface":[{"interface":"vpn","device":"tun"},{"interface":"wan_6","device":"eth"}]}"#).unwrap();
    let cfg =
        network("config interface 'vpn'\n option peeraddr '192.0.2.1'\nconfig device 'wan_6'\n");
    for first in ["eth", "tun"] {
        let path = Path::trace(
            "192.0.2.3".parse().unwrap(),
            Some("192.0.2.4".parse().unwrap()),
            &dump,
            Some(&cfg),
            |_, src| Some(if src.is_some() { first } else { "eth" }.to_owned()),
        );
        assert!(path.interfaces.contains("wan_6"));
        assert_eq!(path.reply(String::new(), String::new(), true), Json::Null);
    }
}
