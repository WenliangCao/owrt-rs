use super::*;
use owrt_ubus::json::parse;

fn source() -> Form {
    Form::new(Access::Ssh,parse(r#"{"s":{".name":"s",".type":"dropbear","Interface":"old","enable":"0","Port":"2277","PasswordAuth":"off","RootPasswordAuth":"off","other":"not part of the projection"},"ignore":{".name":"ignore",".type":"other"}}"#).unwrap(),None).unwrap()
}
const VALUES: &str = r#"[{"id":"s","enable":"0","_direct":"0","DirectInterface":"","Interface":"old","Port":"2277","PasswordAuth":"0","RootPasswordAuth":"0","GatewayPorts":"0"}]"#;

#[test]
fn missing_network_inventory_never_clears_an_existing_binding() {
    let f = source();
    let base = f.baseline();
    assert!(!base.to_compact().contains("other"));
    let v = parse(VALUES).unwrap();
    let plan = f.plan(Action::Save, &base, &v).unwrap();
    let delta = &plan.targets[0].delta;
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
    let delta = &plan.targets[0].delta;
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
            .targets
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
    let f=Form::new(Access::Web,parse(r#"{"main":{".name":"main",".type":"uhttpd","home":"hidden"},"other":{".name":"other",".type":"uhttpd"}}"#).unwrap(),None).unwrap();
    assert_eq!(f.baseline().to_compact(), r#"[{"id":"main"}]"#);
    let request = parse(r#"[{"id":"main","redirect_https":"0"}]"#).unwrap();
    assert!(f.plan(Action::Add, &f.baseline(), &request).is_err());
    let plan = f.plan(Action::Save, &f.baseline(), &request).unwrap();
    assert_eq!(
        plan.targets[0].delta.set,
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
    let none = Form::new(Access::Ssh, Json::Object(Vec::new()), None).unwrap();
    let empty = Json::Array(Vec::new());
    assert!(
        none.plan(Action::Add, &empty, &empty)
            .unwrap()
            .targets
            .is_empty()
    );
    let current = source();
    assert!(
        current
            .plan(Action::Add, &current.baseline(), &empty)
            .is_err()
    );
    let wrong_type = parse(r#"{"main":{".name":"main",".type":"other"}}"#).unwrap();
    assert!(Form::new(Access::Web, wrong_type, None).is_err());
}
