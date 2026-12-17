use super::*;
use owrt_ubus::json::parse;
fn json(s: &str) -> Json {
    parse(s).unwrap()
}

const MIXED: &str = r#"{
"w":{".name":"w",".index":7,".type":"interface","private":"not-for-browser"},
"r":{".name":"r",".index":2,".type":"route","target":"192.0.2.0","netmask":"255.255.255.0","vendor":["not-for-browser"]},
"s":{".name":"s",".index":0,".type":"rule6","disabled":"1","in":"w"}
}"#;

#[test]
fn clone_keeps_extensions_server_side_and_reads_before_inline_changes() {
    let cfg = Config::new(json(MIXED)).unwrap();
    assert!(!cfg.values().to_compact().contains("not-for-browser"));
    let cmd = json(r#"[[],{"r":true,"s":false},["clone","r"]]"#);
    let plan = cfg.plan(&cmd, |_| false).unwrap();
    let item = &plan.add[0];
    let data = &item.values;
    assert_eq!((item.kind, item.after), ("route", None));
    assert_eq!(data.get("vendor"), Some(&json(r#"["not-for-browser"]"#)));
    assert!(data.get("disabled").is_none() && data.get(".name").is_none());
    // Deleting another row’s disable flag suppresses the package reorder.
    let cmd = json(r#"[[],{"r":true,"s":true},["clone","r"]]"#);
    assert_eq!(cfg.plan(&cmd, |_| false).unwrap().add[0].after, Some("r"));
    assert_eq!(plan.updates[0].delta.remove, [string("disabled")]);
    assert_eq!(
        plan.updates[1].delta.set,
        [("disabled".to_owned(), string("1"))]
    );
    let change = Config::new(json(&MIXED.replace("vendor", "extension"))).unwrap();
    assert_ne!(cfg.revision, change.revision);
    assert_eq!(cfg.values(), change.values());
}

#[test]
fn unchanged_target_retains_legacy_mask_but_changed_target_removes_it() {
    let cfg = Config::new(json(MIXED)).unwrap();
    let edit = r#"[[],null,["edit","r",{"target":"192.0.2.0/24","interface":"w","gateway":"","type":"","metric":"4","mtu":"","table":"","source":"","onlink":"0"}]]"#;
    assert!(cfg.plan(&json(edit), |_| false).is_err());
    for (prefix, removed) in [("24", vec![]), ("32", vec![string("netmask")])] {
        let plan = cfg
            .plan(&json(&edit.replace("24", prefix)), |name| name == "w")
            .unwrap();
        assert_eq!(plan.updates.len(), 1);
        assert_eq!(plan.updates[0].delta.remove, removed);
    }
    assert!(
        cfg.plan(&json(&edit.replace("24", "33")), |_| true)
            .is_err()
    );
}

#[test]
fn reject_cross_family_or_hidden_rows_and_partial_flag_sets() {
    let cfg = Config::new(json(MIXED)).unwrap();
    for bad in [
        r#"[[],{"r":true},["save"]]"#,
        r#"[[],{"r":true,"w":false},["save"]]"#,
        r#"[[],{"r":"1","s":false},["save"]]"#,
        r#"[[],{"r":true,"s":false},["remove","w"]]"#,
        r#"[[],{"r":true,"s":false},["clone","w"]]"#,
        r#"[[["r","s",true]],{"r":true,"s":false},["save"]]"#,
        r#"[[],null,["add","route",{}]]"#,
        r#"[[],null,["edit","w",{}]]"#,
        r#"[[],null,["add","interface",{}]]"#,
    ] {
        assert!(cfg.plan(&json(bad), |_| true).is_err(), "{bad}")
    }
}
