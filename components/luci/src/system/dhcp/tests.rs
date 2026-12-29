use super::super::check::dhcp;
use super::*;

// In both installed views, apply validateDUIDIAID, isValidMAC,
// validateHostname, validateTags and the hostid length/hex predicates in
// this order. Include the error class, not just a count of accepted leases.
#[test]
fn original_lease_validators() {
    use sha2::{Digest, Sha256};
    let mut results = Sha256::new();
    let mut pass = 0;
    let mut check = |key: &str, s: &str| {
        match dhcp::invalid("host", key, s) {
            Some(msg) if key == "mac" => results.update(format!("{msg}; invalid MAC: {s}")),
            Some(_) if key == "hostid" => results.update("invalid hostid"),
            Some(msg) => results.update(msg),
            None => {
                pass += 1;
                results.update("pass");
            }
        }
        results.update(b"\n");
    };
    for n in 0..264 {
        for c in ["e", "A", "g"] {
            for suffix in ["", "%", "%0", "%12345678", "%abcdef0AB", "%g", "%ff%0100"] {
                check("duid", &(c.repeat(n) + suffix))
            }
        }
    }
    for a in ["", "0", "00", "A2", "*", "fA", "xz", "123"] {
        for b in ["", "1", "00", "*", "5g", "af"] {
            for tail in [
                "",
                "01:02:03",
                "AA:05:04:03",
                "*:22:aa:7f",
                "0f:FF:22:33:DD",
            ] {
                check("mac", &format!("{a}:{b}:{tail}"))
            }
        }
    }
    for start in ["", "*", "*.", ".", "site.", "_", "a-", "one.two."] {
        for end in [
            "a",
            "a-",
            "-b",
            "_x",
            "x_y",
            "x.y.",
            "ü",
            &"a".repeat(63),
            &"x".repeat(64),
            "*.site.test",
            "_.abc",
            "é",
            "",
        ] {
            check("name", &format!("{start}{end}"))
        }
    }
    for word in [
        "known",
        "!known",
        "known-othernet",
        "!known-othernet",
        "Known",
        "demo",
        "",
        "known-unknown",
    ] {
        check("tag", word)
    }
    for n in 0..20 {
        for c in ["a", "F", "7", "z"] {
            check("hostid", &c.repeat(n))
        }
    }
    assert_eq!(pass, 827);
    assert_eq!(
        crate::staging::hex(&results.finalize()),
        "7703abf940071d8cee3fb471b4fe163f0b9a9b1b0bba33ea9fb4502d3f06fac9"
    );
}

fn fixture() -> (Config, Context) {
    let rows=Rows::new(owrt_ubus::json::parse(r#"{
        "server":{".name":"server",".type":"dnsmasq",".index":0},
        "pool":{".name":"pool",".type":"dhcp",".index":1},
        "label":{".name":"label",".type":"domain",".index":2},
        "other":{".name":"other",".type":"host",".index":3,"mac":["02:FE:00:00:00:33"],"instance":"second","ip":"127.0.0.33"},
        "printer":{".name":"printer",".type":"host",".index":4,"name":"printer","mac":"02:00:00:00:00:32","opaque":"keep","ip":"127.0.0.32"},
        "relay":{".name":"relay",".type":"relay",".index":5,"local_addr":"127.0.0.1"}
    }"#).unwrap()).unwrap();
    let config = Config {
        rows,
        dnsmasq: true,
        odhcpd: false,
        no_odhcpd_v4: false,
    };
    let ctx = Context {
        pools: vec![("127.0.0.1".into(), 8)],
        names: vec!["lo".into()],
        addresses: vec!["192.0.2.1".into()],
    };
    (config, ctx)
}

#[test]
fn unsupported_dhcpv4_cannot_be_enabled_but_can_be_cleared() {
    let (mut config, ctx) = fixture();
    config.dnsmasq = false;
    config.odhcpd = true;
    config.no_odhcpd_v4 = true;
    let only_server = |value| {
        Rows::new(
            owrt_ubus::json::parse(&format!(
                r#"{{"v6":{{".name":"v6",".type":"odhcpd",".index":0,"maindhcp":"{value}"}}}}"#
            ))
            .unwrap(),
        )
        .unwrap()
    };
    let form = |value| {
        let body = r#"[[],{"v6":{"maindhcp":"VALUE","leasefile":"","leasetrigger":"",
            "hostsdir":"","piodir":"","loglevel":"4"}},["save"]]"#;
        owrt_ubus::json::parse(&body.replace("VALUE", value)).unwrap()
    };
    config.rows = only_server(0);
    assert!(matches!(config.plan(&form("1"), &ctx), Err(Status::Bad)));
    assert!(config.plan(&form("0"), &ctx).is_ok());
    config.no_odhcpd_v4 = false;
    assert!(config.plan(&form("1"), &ctx).is_ok());
    config.no_odhcpd_v4 = true;
    config.rows = only_server(1);
    let plan = config.plan(&form("0"), &ctx).unwrap();
    assert_eq!(plan.updates[0].delta.remove, [string("maindhcp")]);
}

const EDIT: &str = r#"[[],null,["edit","printer",{
    "name":"new","mac":["02:00:00:00:00:32"],"ip":"127.0.0.32","leasetime":"",
    "duid":[],"hostid":"","tag":[],"match_tag":["known"],"instance":"","broadcast":"0","dns":"0"
}]]"#;

#[test]
fn one_modal_preserves_opaque_and_scalar_options_and_bypasses_unrelated_invalid_relay() {
    let (config, ctx) = fixture();
    let command = owrt_ubus::json::parse(EDIT).unwrap();
    let plan = config.plan(&command, &ctx).unwrap();
    assert_eq!(plan.updates.len(), 1);
    let changed = &plan.updates[0].delta;
    assert_eq!(
        changed.set,
        [
            ("name".into(), string("new")),
            ("match_tag".into(), Json::Array(vec![string("known")]))
        ]
    );
    assert!(changed.remove.is_empty());
}

#[test]
fn guard_the_entire_static_lease_set_and_visible_grids() {
    let (config, ctx) = fixture();
    for (before, after) in [
        ("127.0.0.32", "127.0.0.33"),
        ("127.0.0.32", "192.0.2.3"),
        ("02:00:00:00:00:32", "02:fe:00:00:00:33"),
        ("\"tag\":[]", "\"tag\":[\"known\"]"),
        ("\"printer\"", "\"label\""),
        ("\"dns\":\"0\"", "\"dns\":\"0\",\"opaque\":\"overwrite\""),
        ("null", "{}"),
        ("\"duid\":[]", "\"duid\":[\"0102%4\"]"),
    ] {
        let command = owrt_ubus::json::parse(&EDIT.replace(before, after)).unwrap();
        assert!(
            matches!(config.plan(&command, &ctx), Err(Status::Bad)),
            "{before}"
        );
    }
    for invalid in [
        r#"[[],{},["tag","lo"]]"#,
        r#"[[],{},["remove","pool"]]"#,
        r#"[[],{},["remove","server"]]"#,
        r#"[[],{},["append","boot6"]]"#,
        r#"[[],{},["append","host"]]"#,
        r#"[[],{},["instance","label"]]"#,
    ] {
        let command = owrt_ubus::json::parse(invalid).unwrap();
        assert!(matches!(config.plan(&command, &ctx), Err(Status::Bad)));
    }
    let without_dynamic_address = EDIT.replace("127.0.0.32", "ignore");
    assert!(
        config
            .plan(
                &owrt_ubus::json::parse(&without_dynamic_address).unwrap(),
                &Context::default()
            )
            .is_ok()
    );
    assert!(matches!(
        config.plan(&owrt_ubus::json::parse(EDIT).unwrap(), &Context::default()),
        Err(Status::Bad)
    ));
}
