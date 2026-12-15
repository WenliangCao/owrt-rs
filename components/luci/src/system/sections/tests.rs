use super::*;
use owrt_ubus::json::parse;

fn source() -> Form {
    Form::new(Editor::Ssh,parse(r#"{"s":{".index":0,".name":"s",".type":"dropbear","Interface":"old","enable":"0","Port":"2277","PasswordAuth":"off","RootPasswordAuth":"off","other":"not part of the projection"},"ignore":{".index":1,".name":"ignore",".type":"other"}}"#).unwrap(),None).unwrap()
}
const VALUES: &str = r#"[{"id":"s","enable":"0","_direct":"0","DirectInterface":"","Interface":"old","Port":"2277","PasswordAuth":"0","RootPasswordAuth":"0","GatewayPorts":"0"}]"#;

#[test]
fn missing_network_inventory_never_clears_an_existing_binding() {
    let f = source();
    let base = f.baseline();
    assert!(!base.to_compact().contains("other"));
    let v = parse(VALUES).unwrap();
    let plan = f.plan(Action::Save, &base, &v).unwrap();
    let delta = &plan.updates[0].delta;
    assert!(delta.set.is_empty() && delta.remove.is_empty());
    let changed = parse(&VALUES.replace("old", "unknown")).unwrap();
    assert!(f.plan(Action::Save, &base, &changed).is_err());
}

#[test]
fn active_bindings_and_two_flag_encodings_have_different_storage_rules() {
    let f = source();
    let new = VALUES
        .replace(r#""enable":"0""#, r#""enable":"1""#)
        .replace(r#""_direct":"0""#, r#""_direct":"1""#)
        .replace(r#""PasswordAuth":"0""#, r#""PasswordAuth":"1""#)
        .replace(r#""GatewayPorts":"0""#, r#""GatewayPorts":"1""#);
    let plan = f
        .plan(Action::Save, &f.baseline(), &parse(&new).unwrap())
        .unwrap();
    let delta = &plan.updates[0].delta;
    assert_eq!(delta.remove, [string("enable"), string("Interface")]);
    assert_eq!(
        delta.set,
        [
            ("_direct".into(), string("1")),
            ("PasswordAuth".into(), string("on")),
            ("GatewayPorts".into(), string("on"))
        ]
    );
}

#[test]
fn reject_stale_unknown_duplicate_and_invalid_inputs_before_changing_sections() {
    let f = source();
    let v = parse(VALUES).unwrap();
    let base = f.baseline();
    assert!(f.plan(Action::Remove("other"), &base, &v).is_err());
    assert!(
        f.plan(Action::Remove("s"), &base, &v)
            .unwrap()
            .updates
            .is_empty()
    );
    assert!(f.plan(Action::Add, &Json::Null, &v).is_err());
    for bad in [
        VALUES.replace("2277", "65536"),
        VALUES.replace("GatewayPorts", "NotAnOption"),
        VALUES.replace(r#""id":"s""#, r#""id":"x""#),
        VALUES.replace("\"0\"", "\"on\""),
    ] {
        assert!(f.plan(Action::Add, &base, &parse(&bad).unwrap()).is_err());
    }
    assert!(
        f.plan(
            Action::Save,
            &base,
            &parse(&format!(
                "[{},{}]",
                &VALUES[1..VALUES.len() - 1],
                &VALUES[1..VALUES.len() - 1]
            ))
            .unwrap()
        )
        .is_err()
    );
}

#[test]
fn only_named_web_main_and_its_single_flag_are_editable() {
    let f=Form::new(Editor::Web,parse(r#"{"main":{".index":0,".name":"main",".type":"uhttpd","home":"hidden"},"other":{".index":1,".name":"other",".type":"uhttpd"}}"#).unwrap(),None).unwrap();
    assert_eq!(
        f.baseline().to_compact(),
        r#"[{"id":"main","type":"uhttpd"}]"#
    );
    let request = parse(r#"[{"id":"main","redirect_https":"0"}]"#).unwrap();
    assert!(f.plan(Action::Add, &f.baseline(), &request).is_err());
    let plan = f.plan(Action::Save, &f.baseline(), &request).unwrap();
    assert_eq!(
        plan.updates[0].delta.set,
        [("redirect_https".into(), string("0"))]
    );
}

#[test]
fn translated_markup_is_not_a_general_html_channel() {
    assert_eq!(
        render::description(r#"<abbr title="A&B">X</abbr><b>unsafe</b>"#),
        r#"<abbr title="A&amp;B">X</abbr>&lt;b&gt;unsafe&lt;/b&gt;"#
    );
    assert!(!render::description(r#"<abbr title="x" other="y">"#).contains("\" other="));
}

#[test]
fn allocation_requires_no_invented_id_and_cannot_skip_existing_rows() {
    let none = Form::new(Editor::Ssh, Json::Object(Vec::new()), None).unwrap();
    let empty = Json::Array(Vec::new());
    assert!(
        none.plan(Action::Add, &empty, &empty)
            .unwrap()
            .updates
            .is_empty()
    );
    let current = source();
    assert!(
        current
            .plan(Action::Add, &current.baseline(), &empty)
            .is_err()
    );
    let wrong_type = parse(r#"{"main":{".index":0,".name":"main",".type":"other"}}"#).unwrap();
    assert!(Form::new(Editor::Web, wrong_type, None).is_err());
}

const PACKAGE: &str = r#"{
    "a":{".type":"client",".name":"a",".index":1,"upgrade_packages":"secret"},
    "second":{".type":"server",".name":"second",".index":3,"rebuilder":"https://single.invalid"},
    "owut":{".type":"owut",".name":"owut",".index":2,"keep":"secret"},
    "s":{".type":"server",".name":"s",".index":0,"url":"x","rebuilder":["one","two"],"extra":"secret"}
}"#;
const EDIT: &str = r#"[
    {"id":"s","url":"x","rebuilder":["one","two"]},
    {"id":"second","url":"","rebuilder":["https://single.invalid"]},
    {"id":"a","login_check_for_upgrades":"0","auto_search":"1","advanced_mode":"0"}
]"#;
fn upgrade() -> Form {
    Form::new(Editor::Upgrade, parse(PACKAGE).unwrap(), None).unwrap()
}

#[test]
fn server_then_client_use_uci_order_and_hide_unrelated_options() {
    let f = upgrade();
    let base = f.baseline();
    assert_eq!(
        base.to_compact(),
        r#"[{"id":"s","type":"server","url":"x","rebuilder":["one","two"]},{"id":"second","type":"server","rebuilder":"https://single.invalid"},{"id":"a","type":"client"}]"#
    );
    let v = parse(EDIT).unwrap();
    let edits = f.plan(Action::Save, &base, &v).unwrap();
    assert!(edits.add.is_empty() && edits.remove.is_empty());
    assert!(edits.updates.iter().all(|t| t.delta.remove.is_empty()));
    assert!(edits.updates[0].delta.set.is_empty());
    assert_eq!(
        edits.updates[1].delta.set,
        [(
            "rebuilder".into(),
            Json::Array(vec![string("https://single.invalid")])
        )]
    );
    assert_eq!(
        edits.updates[2].delta.set,
        [
            ("login_check_for_upgrades".into(), string("0")),
            ("auto_search".into(), string("1")),
            ("advanced_mode".into(), string("0"))
        ]
    );
}

#[test]
fn clearing_and_reordering_rebuilders_are_different_edits() {
    let f = upgrade();
    let values = EDIT
        .replace("\"x\"", "\"\"")
        .replace(r#""one","two""#, "")
        .replace(r#""https://single.invalid""#, "");
    let edits = f
        .plan(Action::Save, &f.baseline(), &parse(&values).unwrap())
        .unwrap();
    assert_eq!(
        edits.updates[0].delta.remove,
        [string("url"), string("rebuilder")]
    );
    assert_eq!(edits.updates[1].delta.remove, [string("rebuilder")]);
    let reverse = parse(&EDIT.replace(r#""one","two""#, r#""two","one""#)).unwrap();
    let edits = f.plan(Action::Save, &f.baseline(), &reverse).unwrap();
    assert_eq!(
        edits.updates[0].delta.set,
        [(
            "rebuilder".into(),
            Json::Array(vec![string("two"), string("one")])
        )]
    );
}

#[test]
fn upgrades_reject_foreign_rows_wrong_types_and_invalid_final_flag() {
    let f = upgrade();
    let base = f.baseline();
    let values = parse(EDIT).unwrap();
    for action in [Action::Add, Action::Remove("a")] {
        assert!(f.plan(action, &base, &values).is_err());
    }
    for bad in [
        EDIT.replace("second", "s"),
        EDIT.replace("second", "owut"),
        EDIT.replace("auto_search", "upgrade_packages"),
        EDIT.replace(r#""1""#, r#""yes""#),
        EDIT.replace(r#""two""#, "null"),
        EDIT.replace(r#""two""#, r#""""#),
        EDIT.replace(r#"["one","two"]"#, r#""one""#),
        EDIT.replace(r#""x""#, r#""\n""#),
        EDIT.replace("one", r"bad\u0000suffix"),
    ] {
        assert!(
            f.plan(Action::Save, &base, &parse(&bad).unwrap()).is_err(),
            "{bad}"
        );
    }
    for bad in [
        PACKAGE.replace("one", "changed"),
        PACKAGE.replace(".index\":0", ".index\":4"),
    ] {
        let changed = Form::new(Editor::Upgrade, parse(&bad).unwrap(), None).unwrap();
        assert!(changed.plan(Action::Save, &base, &values).is_err());
    }
}

#[test]
fn invalid_scalar_or_list_sources_cannot_be_silently_rewritten() {
    for source in [
        PACKAGE.replace(r#""one""#, "false"),
        PACKAGE.replace(r#""x""#, r#"["x"]"#),
        PACKAGE.replace(".index\":0", ".index\":1"),
    ] {
        assert!(Form::new(Editor::Upgrade, parse(&source).unwrap(), None).is_err());
    }
}
