use super::*;
use crate::bus::{Rpc, object};
use owrt_ubus::base64;

#[test]
fn protect_original_names_and_guard_both_directory_boundaries() {
    for name in [
        "d310c6f2833e97f7",
        "openwrt-25.12.pem",
        "openwrt-2.1-x",
        "openwrt-snapshots-ab",
        "MiXeD.pem",
    ] {
        assert!(reserved(name), "{name}");
    }
    for name in ["openwrt-25.pem", "openwrt-25.x", "openwrt-.1", "file.pem"] {
        assert!(!reserved(name), "{name}");
    }
    for name in [
        ".",
        "..",
        "../key",
        "other/key",
        r"other\key",
        "a\nb",
        "file\0etc",
    ] {
        assert_eq!(Store::Apk.new_name(name), Err(Status::Bad));
    }
    assert_eq!(
        Store::Opkg.new_name("d310c6f2833e97f7.pub"),
        Err(Status::Bad)
    );
    assert_eq!(Store::Apk.new_name("file.old.pub").unwrap(), "file.pem");
    assert_eq!(Store::Opkg.new_name("file.old.pub").unwrap(), "file");
}

#[test]
fn envelope_and_ecma_whitespace_are_not_cryptographic_checks() {
    for s in [
        "-----BEGIN PUBLIC KEY-----",
        "-BEGIN RSA PUBLIC KEY-",
        "-BEGIN EC PUBLIC KEY-",
    ] {
        assert!(pem(s))
    }
    for s in [
        "-BEGIN PRIVATE KEY-",
        "-BEGIN RSAPUBLIC KEY-",
        "-BEGIN x PUBLIC KEY-",
        "-BEGIN PUBLIC KEY",
    ] {
        assert!(!pem(s))
    }
    assert!(same_key(" x \t abc\r\n", "\u{feff}x\nabc"));
    assert!(!same_key("x abc", "xabc"));
    assert!(!same_key("x abc", "x\u{85}abc"));
}

struct File {
    kind: &'static str,
    content: Option<&'static str>,
    log: Vec<String>,
    stat: i32,
}

impl Call for File {
    fn call(&mut self, obj: &str, method: &str, args: Json) -> Rpc<Json> {
        if obj == "session" && method == "access" {
            return Ok(object([("access", Json::Bool(true))]));
        }
        assert_eq!(obj, "file");
        assert_eq!(args.get("ubus_rpc_session"), Some(&string("session")));
        self.log.push(method.to_owned());
        let path = args.get("path").and_then(Json::as_str).unwrap();
        match method {
            "stat" => Err(self.stat),
            "list" => Ok(object([(
                "entries",
                Json::Array(
                    self.content
                        .iter()
                        .map(|_| {
                            object([("name", string("test.pem")), ("type", string(self.kind))])
                        })
                        .collect(),
                ),
            )])),
            "read" => Ok(object([(
                "data",
                string(base64::encode(self.content.unwrap_or_default().as_bytes())),
            )])),
            "write" | "remove" => {
                assert_eq!(path, "/etc/apk/keys/test.pem");
                // Deliberately acknowledge a mutation without performing it.
                Ok(Json::Null)
            }
            _ => panic!("unexpected {method}"),
        }
    }
}

fn fixture() -> (Session, File) {
    (
        Session {
            id: "session".into(),
            token: "token".into(),
            acl: Json::Null,
        },
        File {
            kind: "file",
            content: Some("original"),
            log: Vec::new(),
            stat: status::PERMISSION_DENIED,
        },
    )
}

#[test]
fn only_missing_apk_may_select_opkg_for_writes() {
    let (s, mut f) = fixture();
    assert_eq!(Store::visible(&mut f, &s, false), Ok(Store::Opkg));
    assert_eq!(
        Store::visible(&mut f, &s, true),
        Err(Status::Ubus(status::PERMISSION_DENIED))
    );
    for code in [
        status::PERMISSION_DENIED,
        status::TIMEOUT,
        status::CONNECTION_FAILED,
    ] {
        f.stat = code;
        assert_eq!(Store::detect(&mut f, &s), Err(Status::Ubus(code)));
    }
    f.stat = status::NOT_FOUND;
    assert_eq!(Store::detect(&mut f, &s), Ok(Store::Opkg));
}

#[test]
fn nonfiles_collisions_and_stale_confirmation_cannot_mutate() {
    for kind in ["file", "directory", "symlink"] {
        let (s, mut f) = fixture();
        f.kind = kind;
        for edit in [
            Edit::Remove {
                name: "test.pem",
                seen: "previous",
            },
            Edit::Add {
                upload: "test.new",
                data: "-BEGIN PUBLIC KEY- alternative",
            },
        ] {
            assert!(edit.apply(Store::Apk, &mut f, &s).is_err());
        }
        assert!(
            f.log
                .iter()
                .all(|v| v == "list" || (kind == "file" && v == "read"))
        );
    }
}

#[test]
fn require_readback_and_never_repeat_a_mutation() {
    let (s, mut f) = fixture();
    let edit = Edit::Remove {
        name: "test.pem",
        seen: "original",
    };
    assert_eq!(
        edit.apply(Store::Apk, &mut f, &s).err(),
        Some(Status::Unavailable)
    );
    assert_eq!(f.log, ["list", "read", "remove", "list", "read"]);
    f.log.clear();
    f.content = None;
    let edit = Edit::Add {
        upload: "test.pub",
        data: "-BEGIN PUBLIC KEY- sample",
    };
    assert_eq!(
        edit.apply(Store::Apk, &mut f, &s).err(),
        Some(Status::Unavailable)
    );
    assert_eq!(f.log, ["list", "write", "read"]);
}
