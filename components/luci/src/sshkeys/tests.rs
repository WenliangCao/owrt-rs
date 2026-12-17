use super::*;
use owrt_ubus::base64;
fn line(algorithm: &str, fields: &[&[u8]]) -> String {
    let mut wire = Vec::new();
    for part in std::iter::once(algorithm.as_bytes()).chain(fields.iter().copied()) {
        wire.extend_from_slice(&(part.len() as u32).to_be_bytes());
        wire.extend_from_slice(part);
    }
    format!("{algorithm} {}", base64::encode(&wire))
}
#[test]
fn options_preserve_spelling_not_a_reconstructed_authorization() {
    let source = line("ssh-ed25519", &[&[0; 32]]);
    let text = format!(r#"no-pty,from="a, b\"c",no-pty {source} <sample> & comment"#);
    let key = decode(&text).unwrap();
    assert_eq!(
        key.options.into_iter().collect::<Vec<_>>(),
        ["from", "no-pty"]
    );
    assert_eq!(key.comment, "<sample> & comment");
    for prefix in ["# ", "no-pty, ", "from=\"abc ", "from= ", "no-pty,,x "] {
        assert!(decode(&format!("{prefix}{source}")).is_none());
    }
}
#[test]
fn malformed_or_mismatched_fields_are_not_added() {
    let key = line("ssh-ed25519", &[&[0; 32]]);
    for s in [
        line("ssh-ed25519", &[&[0; 31]]),
        line("ssh-ed25519", &[&[0; 32], &[1]]),
        line("ssh-rsa", &[&[1]]),
        line("ecdsa-sha2-nistp384", &[b"nistp256", &[0; 65]]),
        key.replacen("ssh-ed25519", "ssh-rsa", 1),
        format!("{key}\n{key}"),
        "ssh-ed25519 /////w==".to_owned(),
    ] {
        assert_eq!(Edit::Add(&s).apply(Vec::new()), Err("invalid"));
    }
}
#[test]
fn hidden_bytes_and_concurrent_other_entries_survive_edits() {
    let key = line("ssh-ed25519", &[&[0; 32]]);
    let hidden = b"# comments\r\n\xff\x00\nunsupported test\n";
    let second = format!("{key} second");
    let mut original = hidden.to_vec();
    original.extend_from_slice(second.as_bytes());
    original.push(b'\n');
    let added = Edit::Add(&key).apply(original.clone()).unwrap();
    assert_eq!(Edit::Add(&key).apply(added.clone()), Err("duplicate"));
    assert_eq!(Edit::Remove(&key).apply(added).unwrap(), original);
    assert_eq!(Edit::Remove(&key).apply(original), Err("stale"));
    assert_eq!(
        Edit::Remove(&key)
            .apply(format!(" {key}\r\n{key}").into_bytes())
            .unwrap(),
        b"\n"
    );
}
