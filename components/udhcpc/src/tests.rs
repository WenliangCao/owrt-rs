use super::fixtures::*;
use super::hook::Hook;
use super::wire::Packet;
use std::collections::BTreeMap;

#[test]
fn shared_wan_contract_v1() {
    let data = rich_ack();
    let packet = Packet::decode(&data, ID, LINK.mac).unwrap();
    let mut vars = BTreeMap::new();
    Hook::Bound(&packet).visit("eth0.7", |k, v| {
        assert!(
            vars.insert(k.to_owned(), String::from_utf8(v.to_vec()).unwrap())
                .is_none()
        );
    });
    let text = vars
        .iter()
        .map(|(k, v)| format!("{k}={v}\n"))
        .collect::<String>();
    assert_eq!(text, include_str!("wan.env"));
}

// Execute a real callback on the native CI host; a guest cannot exec its
// host's interpreter via user QEMU without an unrelated binfmt setup.
#[cfg(target_arch = "x86_64")]
#[test]
fn custom_callback_is_one_direct_exec_with_inherited_context() {
    use super::{cli::Config, hook::callback};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    let dir = temp("exec");
    let script = dir.join("option hook");
    fs::write(
        &script,
        br#"#!/bin/sh
printf '%s\n' "$0" "$#" "$1" "$INTERFACE" "$interface" "$subnet" "$mask" "$domain" "$CUSTOM"
exit 17
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let cfg = Config::parse(["-ieth0.7".into(), "-s".into(), script.clone().into()]).unwrap();
    let data = rich_ack();
    let packet = Packet::decode(&data, ID, LINK.mac).unwrap();
    let result = callback(&cfg.script, &cfg.interface, Hook::Renew(&packet))
        .env("INTERFACE", "wan")
        .env("CUSTOM", "a b\nc")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(17));
    assert_eq!(
        result.stdout,
        format!(
            "{}\n1\nrenew\nwan\neth0.7\n255.255.255.0\n24\nexample.test extra.test\na b\nc\n",
            script.display()
        )
        .as_bytes()
    );
    fs::remove_dir_all(dir).unwrap();
}
