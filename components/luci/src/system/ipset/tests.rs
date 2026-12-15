use super::*;
use owrt_ubus::json::parse;
fn json(s: &str) -> Json {
    parse(s).unwrap()
}

fn sample() -> Rows {
    Rows::new(json(r#"{
"main":{".name":"main",".index":1,".type":"ipset","name":"campus","vendor":"other","match":"src_net"},
"off":{".name":"off",".index":3,".type":"ipset","name":"two","match":["dest_ip","src_port"],"enabled":"1"},
"other":{".name":"other",".index":2,".type":"rule","enabled":"0","name":"unrelated"}
}"#)).unwrap()
}

#[test]
fn projection_limits_fields_and_does_not_change_storage() {
    let rows = sample();
    let shown = projection(&rows, |_| None).unwrap();
    assert!(shown.get("other").is_none());
    let main = shown.get("main").unwrap();
    assert!(main.get("vendor").is_none());
    assert_eq!(main.get("match"), Some(&json(r#"["src_net"]"#)));
    assert_eq!(text(rows.find("main").unwrap().1, "match"), Some("src_net"));
}

#[test]
fn removal_of_an_explicit_default_also_suppresses_reordering() {
    let rows = sample();
    for (on, after) in [("true", None), ("false", Some("main"))] {
        let cmd = json(&format!(
            r#"[[],{{"main":false,"off":{on}}},["clone","main"]]"#
        ));
        let plan = rows
            .plan(CONFIG, KINDS, Flag::Enabled, &cmd, |_, _, _| unreachable!())
            .unwrap();
        let item = &plan.add[0];
        assert_eq!(item.after, after);
        assert_eq!(text(&item.values, "vendor"), Some("other"));
        assert!(item.values.get("enabled").is_none());
        assert_eq!(
            plan.updates[0].delta.set,
            [("enabled".to_owned(), string("0"))]
        );
    }
}

#[test]
fn cannot_target_a_rule_or_order_across_types() {
    let rows = sample();
    for cmd in [
        r#"[[],{"main":true,"off":true},["clone","other"]]"#,
        r#"[[],{"main":true,"other":true},["save"]]"#,
        r#"[[["other","off",true]],{"main":true,"off":true},["save"]]"#,
        r#"[[],null,["add","rule",{}]]"#,
        r#"[[],null,["edit","other",{}]]"#,
    ] {
        assert!(
            rows.plan(
                CONFIG,
                KINDS,
                Flag::Enabled,
                &json(cmd),
                |_, _, _| unreachable!()
            )
            .is_err()
        );
    }
}

#[test]
fn modal_never_supplies_the_inline_flag_or_a_path_outside_the_picker() {
    let sample = r#"{"name":"demo","comment":"","family":"ipv4","match":["ip"],"entry":["192.0.2.1"],"loadfile":"/old/file","maxelem":"","counters":"0","timeout":"0"}"#;
    let old = json(r#"{"loadfile":"/old/file"}"#);
    let values = json(sample);
    assert!(detail(&old, &values, |_| Err(Status::Bad)).is_ok());
    assert!(detail(&Json::Null, &values, |_| Err(Status::Bad)).is_err());
    for bad in [
        sample.replace("comment", "enabled"),
        sample.replace("ipv4", "ipv5"),
        sample.replace("[\"ip\"]", "[]"),
        sample.replace("192.0.2.1", "300.0.0.0"),
        sample.replace("demo", "9first"),
        sample.replace("demo", "a\\nline"),
    ] {
        assert!(detail(&old, &json(&bad), |_| Ok(())).is_err());
    }
}
