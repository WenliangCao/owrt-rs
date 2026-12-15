use super::*;
use stage::Edit;

fn json(value: &str) -> Json {
    owrt_ubus::json::parse_unique(value.as_bytes()).unwrap()
}
fn grid() -> Grid {
    Grid::new(json(r#"{
        "two":{".name":"two",".type":"led",".index":3,"sysfs":"green","trigger":"none","default":"0"},
        "core":{".name":"core",".type":"system",".index":0,"hostname":"private"},
        "one":{".name":"one",".type":"led",".index":1,"sysfs":"red","trigger":"netdev","dev":"br-lan","mode":"link rx","owner":"private"},
        "clock":{".name":"clock",".type":"timeserver",".index":2}
    }"#)).unwrap()
}
fn lights() -> Result<Lights, Status> {
    Lights::from(json(
        r#"{"red":{"triggers":["netdev","timer","other"]},"green":{"triggers":["none","timer","heartbeat"]}}"#,
    ))
}

#[test]
fn options_are_a_union_in_plugin_order_not_arbitrary_kernel_strings() {
    assert_eq!(
        lights().unwrap().triggers,
        [
            Trigger::Timer,
            Trigger::Off,
            Trigger::Network,
            Trigger::Heartbeat
        ]
    );
    for invalid in [
        r#"{"red":{"triggers":[5]}}"#,
        r#"{"../red":{"triggers":[]}}"#,
        r#"{"red":{}}"#,
    ] {
        assert!(Lights::from(json(invalid)).is_err());
    }
}
#[test]
fn moves_use_only_led_names_but_keep_interleaved_sections() {
    let grid = grid();
    assert!(!grid.baseline().to_compact().contains("private"));
    let plan = grid
        .plan(
            &json(r#"["save"]"#),
            &json(r#"[["two","one",false]]"#),
            || panic!(),
        )
        .unwrap();
    assert_eq!(plan.order, ["core", "two", "one", "clock"]);
    for bad in [
        r#"[["core","two",true]]"#,
        r#"[["one","clock",true]]"#,
        r#"[["two","two",false]]"#,
        r#"[["two","one",1]]"#,
    ] {
        assert!(
            grid.plan(&json(r#"["save"]"#), &json(bad), || panic!())
                .is_err()
        );
    }
    for id in ["core", "clock", "invalid", "@led[0]"] {
        let remove = Json::Array(vec![string("remove"), string(id)]);
        assert!(grid.plan(&remove, &json("[]"), || panic!()).is_err());
    }
}
#[test]
fn hidden_options_are_deleted_only_on_the_edited_led() {
    let grid = grid();
    let plan=grid.plan(&json(r#"["edit","one",{"name":"Blink","sysfs":"red","trigger":"timer","interval":"","delayon":"25","delayoff":"100"}]"#),&json("[]"),lights).unwrap();
    let Edit::Update(target) = plan.edit else {
        panic!()
    };
    assert_eq!(target.delta.remove, [string("dev"), string("mode")]);
    assert_eq!(
        Json::Object(target.delta.set),
        json(r#"{"name":"Blink","trigger":"timer","delayon":"25","delayoff":"100"}"#)
    );
}

#[test]
fn modes_are_ordered_and_activity_fields_cannot_target_other_options() {
    let available = lights().unwrap();
    let fields = r#"{"name":"","sysfs":"red","trigger":"netdev","interval":"","dev":"lo","mode":["rx","link","tx"]}"#;
    let valid = available.edit(&Json::Null, &json(fields)).unwrap();
    assert_eq!(
        Json::Object(valid.set).get("mode"),
        Some(&json(r#"["link","tx","rx"]"#))
    );
    for bad in [
        fields.replace("red", "absent"),
        fields.replace("netdev", "other"),
        fields.replace("lo", "../green"),
        fields.replace("tx", "rx"),
        fields.replace("tx", "bogus"),
        fields.replace("interval", "hostname"),
        fields.replace("mode", "default"),
        fields.replace("link", "link tx"),
    ] {
        assert!(available.edit(&Json::Null, &json(&bad)).is_err(), "{bad}");
    }
}

#[test]
fn unseen_network_modes_are_not_discarded_on_a_name_edit() {
    let available = lights().unwrap();
    let input = json(
        r#"{"name":"renamed","sysfs":"red","trigger":"netdev","interval":"","dev":"lo","mode":["tx"]}"#,
    );
    for old in [
        json(r#"{"mode":"tx custom"}"#),
        json(r#"{"mode":["tx","custom"]}"#),
    ] {
        let edit = available.edit(&old, &input).unwrap();
        assert!(
            !edit.remove.contains(&string("mode"))
                && !edit.set.iter().any(|(key, _)| key == "mode")
        );
        assert!(available.edit(&old,&json(r#"{"name":"renamed","sysfs":"red","trigger":"netdev","interval":"","dev":"lo","mode":[]}"#)).is_err());
    }
}
