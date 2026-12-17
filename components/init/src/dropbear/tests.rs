//! Compare full service.set envelopes, including order, against the
//! independently captured H/V scripts. No daemon, credential or network.
use super::*;
use crate::catalog::{UNITS, Unit};
use owrt_ubus::{convert::fields_to_json, json::parse};

const REGISTRATIONS: &str = include_str!("registrations.json");
const MULTI: &str = r#"config dropbear 'feature'
 option PasswordAuth '0'
 option RootPasswordAuth '0'
 option RootLogin 'off'
 option GatewayPorts 'yes'
 option LocalPortForward 'false'
 option RemotePortForward 'no'
 option ForceCommand 'service fixture only'
 option SSHKeepAlive '22'
 option IdleTimeout '99'
 option MaxAuthTries '5'
 option RecvWindowSize '11655111'
 option Port '2222'
 option BannerFile '/etc/dropbear/banner'
 list keyfile '/etc/dropbear/extra-one'
 list keyfile '/etc/dropbear/rejected'
 list keyfile '/etc/dropbear/extra-two'
config dropbear 'quiet'
 option Port '2223'
 option SSHKeepAlive '0'
 option MaxAuthTries '0'
 option mdns '0'
config dropbear 'off'
 option enable '0'
 option Interface 'unused'"#;
const NETWORK: &str = r#"config dropbear 'direct'
 option DirectInterface '  loopback   absent  '
 option Interface 'shadowed'
config dropbear 'missing'
 option DirectInterface 'absent'
config dropbear 'by_ip'
 option Interface 'loopback'
 option Port '2223'
config dropbear 'none'
 option Interface 'absent'
 option Port '2222'"#;
const LOOPBACK: &str = r#"{"interface":[{"interface":"loopback","up":true,"l3_device":"lo","ipv4-address":[{"address":"127.0.0.1"}]}]}"#;

fn paths(input: &str) -> String {
    // Only regular-file metadata is required by the UCI file rules.
    // The verifier below is a pure function, not the key provider.
    input
        .replace("/etc/dropbear/extra-one", "Cargo.toml")
        .replace("/etc/dropbear/fixture", "Cargo.toml")
        .replace("/etc/dropbear/rejected", "src/main.rs")
        .replace("/etc/dropbear/extra-two", "src/units.rs")
        .replace("/etc/dropbear/banner", "src/catalog.rs")
        .replace("/etc/dropbear/absent", "Cargo.toml/absent")
}

fn reference(window: &str) -> Json {
    let reference = parse(&paths(REGISTRATIONS)).unwrap();
    let defaults = reference.get("no-sections").unwrap();
    let entry = reference.get(window).unwrap();
    let Json::Object(mut envelope) = defaults.clone() else {
        unreachable!()
    };
    for (key, value) in &mut envelope {
        if let Some(field) = entry.get(key) {
            *value = field.clone()
        }
    }
    Json::Object(envelope)
}

fn run(
    input: &str,
    alias: bool,
    boot: bool,
    defaults: bool,
    network: Option<&str>,
) -> (Json, bool) {
    let system=legacy::parse(b"config service\n option respawn_threshold '1234'\n option respawn_timeout '3'\n option respawn_retry '6'\n").unwrap();
    let sections = legacy::parse(paths(input).as_bytes()).unwrap();
    let spec = *UNITS.iter().find(|s| s.unit == Unit::Dropbear).unwrap();
    let path = if alias {
        "/etc/rc.d/S19dropbear"
    } else {
        "/etc/init.d/dropbear"
    };
    let mut reg = Registration::new(spec, path, false);
    let mut reads = 0;
    let upgrade = project(
        &mut reg,
        &sections,
        &system,
        boot,
        defaults,
        || {
            reads += 1;
            parse(network.expect("unexpected netifd call")).unwrap()
        },
        |key| matches!(key, "Cargo.toml" | "src/units.rs"),
    )
    .unwrap();
    assert_eq!(reads, usize::from(network.is_some()));
    (
        fields_to_json(reg.finish().unwrap().payload()).unwrap(),
        upgrade,
    )
}

#[test]
fn startup_reload_and_validation_against_image() {
    let base = "config dropbear 'base'";
    let bad = r#"config dropbear 'badport'
 option Port '65536'
config dropbear 'badbool'
 option enable 'not-bool'
config dropbear 'badvalue'
 option SSHKeepAlive '-7'
config dropbear 'missingfile'
 list keyfile '/etc/dropbear/absent'
config dropbear 'brokenbanner'
 option BannerFile '/etc/dropbear/absent-banner'
config dropbear 'good'
 option Port '8080'"#;
    for (name, input, alias) in [
        ("no-sections", "", false),
        ("boot", base, true),
        ("multi", MULTI, false),
        ("invalid", bad, false),
    ] {
        assert_eq!(
            run(input, alias, alias, true, None),
            (reference(name), false),
            "{name}"
        );
    }
    let spec = *UNITS.iter().find(|s| s.unit == Unit::Dropbear).unwrap();
    assert_eq!(
        spec.links().collect::<Vec<_>>(),
        ["S19dropbear", "K50dropbear"]
    );
    assert_eq!(
        spec.descriptor(),
        "#!/usr/libexec/owrt-init\nSTART=19\nSTOP=50\nUSE_PROCD=1\n"
    );
}

#[test]
fn binding_never_invents_a_wildcard_after_boot() {
    assert_eq!(
        run(NETWORK, false, true, true, Some(LOOPBACK)).0,
        reference("if-boot")
    );
    let Json::Object(mut row) = reference("if-start") else {
        unreachable!()
    };
    let (_, Json::Object(instances)) = row.iter_mut().find(|(key, _)| key == "instances").unwrap()
    else {
        unreachable!()
    };
    let (name, excluded) = instances.pop().unwrap();
    assert_eq!(name, "instance3");
    assert_eq!(
        excluded.get("command").unwrap().to_compact(),
        r#"["/usr/sbin/dropbear","-F","-P","/var/run/dropbear.none.pid","-p","2222","-K","300","-T","3"]"#
    );
    assert_eq!(
        run(NETWORK, false, false, true, Some(LOOPBACK)).0,
        Json::Object(row)
    );
    let (failed, _) = run(NETWORK, false, false, true, Some("null"));
    assert_eq!(failed.get("instances").unwrap().to_compact(), "{}");
    assert_eq!(failed.get("triggers"), reference("if-boot").get("triggers"));
    let input = r#"config dropbear 'multi'
 option Interface ' loopback  loopback  loopback  loopback loopback loopback loopback loopback loopback loopback loopback loopback '"#;
    assert_eq!(
        run(input, false, false, true, Some(LOOPBACK)).0,
        reference("ports-limit")
    );
}

#[test]
fn disabled_and_deferred_networks_do_not_read_netifd() {
    let cfg = "config dropbear 'wait'\n list Interface 'loopback'\n list Interface 'absent'\n list Interface 'loopback'\nconfig dropbear 'ignored'\n option enable '0'\n option DirectInterface 'ignored'\n";
    let (waiting, _) = run(cfg, false, true, true, None);
    assert_eq!(waiting.get("instances").unwrap().to_compact(), "{}");
    assert_eq!(waiting, reference("wait-boot"));
    assert_eq!(
        run(cfg, false, false, true, Some(LOOPBACK)).0,
        reference("wait-start")
    );
}
#[test]
fn configured_identities_do_not_fall_back_to_defaults() {
    let old = r#"config dropbear 'old'
 option rsakeyfile '/etc/dropbear/extra-one'"#;
    assert_eq!(
        run(old, false, false, false, None),
        (reference("legacy"), true)
    );
    assert_eq!(
        run(
            &old.replace("option rsakeyfile", "list keyfile"),
            false,
            false,
            false,
            None
        ),
        (reference("legacy"), false)
    );
    assert_eq!(
        run(
            &old.replace("extra-one", "rejected"),
            false,
            false,
            true,
            None
        ),
        (reference("no-sections"), false)
    );
    for (input, defaults) in [
        ("config dropbear 'base'", false),
        ("config dropbear 'bad'\n option Port '0'", true),
        (
            "config dropbear 'bad'\n list PasswordAuth '0'\n list PasswordAuth '1'",
            true,
        ),
    ] {
        assert_eq!(
            run(input, false, false, defaults, None),
            (reference("no-sections"), false)
        );
    }
}

#[test]
fn invalid_sections_keep_repair_triggers_but_not_disabled_watches() {
    let watch = r#"config dropbear 'off'
 option enable '0'
 option Interface 'absent'
config dropbear 'bad'
 option Port '65600'
 option Interface 'invalid'"#;
    assert_eq!(
        run(watch, false, false, true, None).0,
        reference("invalid-watch")
    );
    let spaces = r#"config dropbear 'order'
 option DirectInterface '   '
 option Interface '  '
 option ForceCommand 'test fixture only'
 option PasswordAuth 'yes'
 option RootPasswordAuth 'off'
 option mdns 'off'
 option Port '2222'"#;
    assert_eq!(run(spaces, false, false, true, None).0, reference("args"));
}

#[test]
fn preserve_numeric_spelling_without_relaxing_credentials() {
    let input = r#"config dropbear 'no_custom'
 list keyfile '/etc/dropbear/rejected'
config dropbear 'text'
 option keyfile '/etc/dropbear/fixture'
 option Port '0022'
config dropbear 'uppercase'
 option PasswordAuth 'OFF'
 option RootPasswordAuth 'NO'
 option RootLogin 'FALSE'
 option Port '2223'
config dropbear 'zero'
 option Port '0'
config dropbear 'option_zero'
 option MaxAuthTries '0'
 option RecvWindowSize '0'
 option IdleTimeout '0'
 option SSHKeepAlive '0'
 option mdns '0'"#;
    let mut expected = reference("edge");
    let Json::Object(row) = &mut expected else {
        unreachable!()
    };
    let (_, Json::Object(entries)) = row.iter_mut().find(|(key, _)| key == "instances").unwrap()
    else {
        unreachable!()
    };
    assert_eq!(entries.len(), 5);
    // The Shell skips the unusable custom identity and the uppercase
    // restrictions and accepts port zero. Do not register those listeners.
    let mut text = entries[1].1.clone();
    let Json::Object(instance) = &mut text else {
        unreachable!()
    };
    let (_, Json::Array(command)) = instance.iter_mut().find(|(k, _)| k == "command").unwrap()
    else {
        unreachable!()
    };
    assert_eq!(command[5].as_str(), Some("0022"));
    // A scalar keyfile was silently ignored by config_list_foreach.
    // Treat it as one explicit verified entry, not a request for defaults.
    command.splice(
        6..6,
        [Json::Str("-r".into()), Json::Str("Cargo.toml".into())],
    );
    let last = entries[4].1.clone();
    *entries = vec![("instance1".into(), text), ("instance2".into(), last)];
    assert_eq!(run(input, false, false, true, None), (expected, false));
}
