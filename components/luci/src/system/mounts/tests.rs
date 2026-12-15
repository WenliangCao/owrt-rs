use super::*;

fn json(s: &str) -> Json {
    owrt_ubus::json::parse_unique(s.as_bytes()).unwrap()
}

fn config() -> Config {
    Config::new(json(r#"{
      "main":{".name":"main",".type":"mount",".index":2,"uuid":"A","target":"/mnt/Demo","vendor":"untouched","enabled":"0"},
      "other":{".name":"other",".type":"mount",".index":4,"target":"/mnt/Extra"},
      "extra":{".name":"extra",".type":"vendor",".index":3,"note":"private"},
      "ram":{".name":"ram",".type":"swap",".index":1,"device":"/dev/test"}
    }"#)).unwrap()
}

fn flags() -> Json {
    json(
        r#"{"":{"anon_swap":false,"anon_mount":false,"auto_swap":true,"auto_mount":true,"check_fs":false}}"#,
    )
}
fn enabled() -> Json {
    json(r#"{"main":false,"other":true,"ram":true}"#)
}

#[test]
fn a_new_global_is_virtual_and_selector_changes_retire_only_inactive_keys() {
    let c = config();
    let values = c.values().to_compact();
    assert!(!values.contains("private") && !values.contains("untouched"));
    let cmd = json(
        r#"["edit","main",{"enabled":true,"match":"label","value":"Extra & data","target":"/mnt/Demo","fstype":"","options":""}]"#,
    );
    let plan = c
        .plan(
            &flags(),
            &enabled(),
            &json(r#"[["other","main",false]]"#),
            &cmd,
            || panic!(),
        )
        .unwrap();
    assert_eq!(plan.add.len(), 1);
    assert_eq!(plan.add[0].kind, "global");
    let change = &plan.updates[0].delta;
    assert_eq!(change.remove, vec![string("uuid")]);
    let set = Json::Object(change.set.clone());
    assert_eq!(text(&set, "label"), Some("Extra & data"));
    assert_eq!(text(&set, "enabled"), Some("1"));
    assert_eq!(
        c.rows
            .reorder(&json(r#"[["other","main",false]]"#), &["mount", "swap"])
            .unwrap(),
        ["ram", "other", "main", "extra"]
    );
}

#[test]
fn order_edit_and_flags_cannot_cross_a_table_or_an_unknown_section() {
    let c = config();
    for moves in [
        r#"[["main","ram",true]]"#,
        r#"[["main","extra",false]]"#,
        r#"[["main","main",false]]"#,
    ] {
        assert!(
            c.plan(&flags(), &enabled(), &json(moves), &json("[]"), || panic!())
                .is_err()
        );
    }
    for cmd in [
        r#"["remove","extra"]"#,
        r#"["remove","@mount[0]"]"#,
        r#"["add","global",{}]"#,
        r#"["edit","ram",{"enabled":true,"match":"device","value":"/dev/test","options":"rw"}]"#,
        r#"["edit","ram",{"enabled":true,"match":"device","value":"/dev/../test"}]"#,
        r#"["edit","ram",{"enabled":true,"match":"device","value":"-a"}]"#,
        r#"["edit","ram",{"enabled":true,"match":"label","value":"bad\nname"}]"#,
        r#"["edit","main",{"enabled":true,"match":"label","value":"D","target":"/","fstype":"not-offered","options":""}]"#,
    ] {
        assert!(
            c.plan(&flags(), &enabled(), &json("[]"), &json(cmd), || Ok(
                BTreeSet::new()
            ))
            .is_err(),
            "{cmd}"
        );
    }
    assert!(
        c.plan(
            &flags(),
            &json(r#"{"main":false,"other":true,"extra":true}"#),
            &json("[]"),
            &json("[]"),
            || panic!()
        )
        .is_err()
    );
}

#[test]
fn live_unmount_requires_one_current_non_system_path_and_matching_device() {
    let listed = |p: &str| crate::bus::object([("device", string("disk")), ("mount", string(p))]);
    let path = "/mnt/Demo disk";
    let row = listed(path);
    assert_eq!(
        resolve(std::slice::from_ref(&row), "disk", path).unwrap(),
        path
    );
    assert!(resolve(std::slice::from_ref(&row), "replaced", path).is_err());
    assert!(resolve(&[row.clone(), row], "disk", path).is_err());
    for path in [
        "/",
        "/rom",
        "/overlay",
        "/dev/shm",
        "/tmp/s",
        "/proc/1",
        "/sys/class",
        "-a",
        "/mnt/../rom",
        "/mnt//a",
        "/mnt/a/",
        "/mnt/a\0",
    ] {
        assert!(resolve(&[listed(path)], "disk", path).is_err(), "{path}");
    }
}

#[test]
fn the_replace_revision_covers_hidden_options_and_validates_known_field_types() {
    let data = r#"{"g":{".name":"g",".index":0,".type":"global","extra":"old","auto_swap":"1"}}"#;
    let old = Config::new(json(data)).unwrap();
    let new = Config::new(json(&data.replace("old", "new"))).unwrap();
    assert_ne!(old.revision, new.revision);
    assert!(Config::new(json(&data.replace("\"1\"", "[]"))).is_err());
}
