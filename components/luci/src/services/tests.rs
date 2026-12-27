use super::*;
use crate::bus::Rpc;
use owrt_ubus::json::parse;

#[test]
fn boundary_trim_and_internal_newlines_match_the_form() {
    for (input, want) in [
        ("", "\n"),
        ("  \r\n\t", "\n"),
        ("\u{feff} # A\r\n # B \n", "# A\n # B\n"),
        ("\u{85}# comment\u{85}", "\u{85}# comment\u{85}\n"),
    ] {
        assert_eq!(normalize(input).unwrap(), want);
        assert_eq!(normalize(want).unwrap(), want);
    }
    assert_eq!(normalize("a\0b"), Err(Status::Bad));
    assert_ne!(
        Editor::Schedule.revision(None),
        Editor::Schedule.revision(Some(""))
    );
    assert_ne!(
        Editor::Startup.revision(None),
        Editor::Schedule.revision(None)
    );
}

#[test]
fn only_started_priorities_below_100_with_stable_tie_order() {
    let data=parse(r#"{"z":{"start":41,"enabled":true},"stop":{"stop":4},"a":{"start":41,"enabled":false},"late":{"start":100,"enabled":true},"early":{"start":0,"enabled":true},"../x":{"start":0,"enabled":true}}"#).unwrap();
    let rows = units::list(&data);
    assert_eq!(
        rows.iter().map(|u| u.name).collect::<Vec<_>>(),
        ["early", "z", "a"]
    );
    assert!(rows[1].enabled && !rows[2].enabled);
}

fn session() -> Session {
    Session {
        id: "session".into(),
        token: "token".into(),
        acl: Json::Null,
    }
}
#[derive(Default)]
struct Recorder {
    log: Vec<String>,
    deny: &'static str,
    failure: &'static str,
    stored: Option<String>,
    enabled: bool,
    noop: bool,
    custom: bool,
}
impl Call for Recorder {
    fn call(&mut self, obj: &str, method: &str, args: Json) -> Rpc<Json> {
        assert_eq!(args.get("ubus_rpc_session"), Some(&string("session")));
        if obj == "session" {
            return Ok(object([(
                "access",
                Json::Bool(args.get("function") != Some(&string(self.deny))),
            )]));
        }
        self.log.push(format!("{obj}.{method}"));
        if method == self.failure {
            return Err(status::TIMEOUT);
        }
        match (obj, method) {
            ("file", "read") => {
                assert_eq!(
                    args.get("path"),
                    Some(&string(if self.custom {
                        "/etc/firewall.user"
                    } else {
                        "/etc/crontabs/root"
                    }))
                );
                self.stored
                    .as_ref()
                    .map(|v| object([("data", string(v))]))
                    .ok_or(status::NOT_FOUND)
            }
            ("file", "write") => {
                assert_eq!(
                    args.get("path"),
                    Some(&string(if self.custom {
                        "/etc/firewall.user"
                    } else {
                        "/etc/crontabs/root"
                    }))
                );
                assert_eq!(args.get("mode"), Some(&Json::Int(420)));
                if !self.noop {
                    self.stored = args.get("data").and_then(Json::as_str).map(str::to_owned)
                }
                Ok(Json::Null)
            }
            ("file", "exec") => {
                assert_eq!(
                    args.get("command"),
                    Some(&string(if self.custom {
                        "/etc/init.d/firewall"
                    } else {
                        "/etc/init.d/cron"
                    }))
                );
                assert_eq!(
                    args.get("params"),
                    Some(&Json::Array(vec![string(if self.custom {
                        "restart"
                    } else {
                        "reload"
                    })]))
                );
                Ok(object([("code", Json::Int(0))]))
            }
            ("rc", "list") => {
                assert_eq!(args.get("skip_running_check"), Some(&Json::Bool(true)));
                Ok(object([(
                    "sample",
                    object([
                        ("start", Json::Int(41)),
                        ("enabled", Json::Bool(self.enabled)),
                    ]),
                )]))
            }
            ("rc", "init") => {
                assert_eq!(args.get("name"), Some(&string("sample")));
                if !self.noop {
                    self.enabled = args.get("action") == Some(&string("enable"));
                }
                Ok(Json::Null)
            }
            _ => panic!("unexpected call: {obj}.{method}"),
        }
    }
}

#[test]
fn reconcile_links_and_never_retry_an_ambiguous_action() {
    let s = session();
    let mut b = Recorder::default();
    for (name, action) in [
        ("../x", "start"),
        ("sample", "running"),
        ("/x", "stop"),
        ("", "reload"),
    ] {
        assert_eq!(units::act(&mut b, &s, name, action), Err(Status::Bad));
    }
    assert!(b.log.is_empty());
    assert_eq!(
        units::act(&mut b, &s, "unlisted", "restart"),
        Err(Status::NotFound)
    );
    b.log.clear();
    units::act(&mut b, &s, "sample", "enable").unwrap();
    units::act(&mut b, &s, "sample", "enable").unwrap();
    assert_eq!(b.log, ["rc.list", "rc.init", "rc.list", "rc.list"]);
    b.noop = true;
    assert_eq!(
        units::act(&mut b, &s, "sample", "disable"),
        Err(Status::Unavailable)
    );
    b.log.clear();
    b.failure = "init";
    assert_eq!(
        units::act(&mut b, &s, "sample", "reload"),
        Err(Status::Ubus(status::TIMEOUT))
    );
    assert_eq!(b.log, ["rc.list", "rc.init"]);
    b.deny = "init";
    b.log.clear();
    assert_eq!(
        units::act(&mut b, &s, "sample", "stop"),
        Err(Status::Ubus(status::PERMISSION_DENIED))
    );
    assert_eq!(b.log, ["rc.list"]);
}

#[test]
fn a_saved_file_and_a_reloaded_service_are_not_the_same_event() {
    // Each run takes the real, nonblocking edit lock on the CGI executable.
    let s = session();
    let firewall = Editor::route("admin/network/firewall/custom").unwrap();
    assert_ne!(firewall.revision(None), Editor::Schedule.revision(None));
    for editor in [Editor::Schedule, firewall] {
        let old = editor.revision(None);
        let mut b = Recorder {
            custom: editor == firewall,
            ..Default::default()
        };
        assert!(editor.write(&mut b, &s, "stale", "# data").is_err());
        assert_eq!(b.log, ["file.read"]);
        b.log.clear();
        b.noop = true;
        assert!(editor.write(&mut b, &s, &old, "# data").is_err());
        assert_eq!(b.log, ["file.read", "file.write", "file.read"]);
        b.log.clear();
        b.noop = false;
        b.failure = "write";
        assert!(editor.write(&mut b, &s, &old, "# data").is_err());
        assert_eq!(b.log, ["file.read", "file.write"]);
        for (deny, failure) in [("exec", ""), ("", "exec"), ("", "")] {
            b.log.clear();
            b.deny = deny;
            b.failure = failure;
            let rev = editor.revision(b.stored.as_deref());
            let result = editor.write(&mut b, &s, &rev, " # A\r\n# B\t").unwrap();
            let answer = owrt_ubus::json::parse_unique(&result.body).unwrap();
            assert_eq!(answer.get("text"), Some(&string("# A\n# B\n")));
            assert_eq!(b.stored.as_deref(), Some("# A\n# B\n"));
            assert_eq!(
                answer.get("reloaded"),
                Some(&Json::Bool(deny.is_empty() && failure.is_empty()))
            );
            let calls = ["file.read", "file.write", "file.read", "file.exec"];
            assert_eq!(b.log, calls[..if deny.is_empty() { 4 } else { 3 }]);
        }
    }
    schedule_page_posts_the_rendered_revision();
}

fn schedule_page_posts_the_rendered_revision() {
    // Shares the test above so both real edit-lock users run serially.
    let route = "admin/system/crontab";
    let editor = Editor::route(route).unwrap();
    let session = session();
    let catalog = crate::i18n::Catalog::read("en".into());
    let page = Page {
        requested_path: route,
        lang: &catalog,
        theme: crate::config::Theme::Auto,
        host: "fixture",
        recovery: false,
    };
    let mut bus = Recorder {
        stored: Some("# previous\n".into()),
        ..Default::default()
    };
    let rendered =
        |bus: &mut Recorder, writable| editor.view(&page, bus, &session, writable).unwrap();
    let attr = |html: &str, name: &str| {
        html.split_once(&format!("{name}=\""))
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0
            .to_owned()
    };
    let initial = rendered(&mut bus, true);
    assert!(initial.contains("# previous\n"));
    let token = attr(&initial, "data-token");
    let revision = attr(&initial, "data-revision");

    let post = |rev: &str, query: &str| {
        let body =
            format!("token={token}&action=save&revision={rev}&text=%20%23+A%0D%0A%23+%26+B%09");
        let path = format!("/{route}");
        let length = body.len().to_string();
        Request::read_from(
            |name| {
                Some(
                    match name {
                        "PATH_INFO" => &path,
                        "REQUEST_METHOD" => "POST",
                        "CONTENT_TYPE" => "application/x-www-form-urlencoded; charset=UTF-8",
                        "CONTENT_LENGTH" => &length,
                        "QUERY_STRING" => query,
                        _ => return None,
                    }
                    .to_owned(),
                )
            },
            body.as_bytes(),
        )
        .ok()
        .unwrap()
    };

    let readonly = rendered(&mut bus, false);
    assert!(readonly.contains("rows=\"25\" disabled"));
    assert!(readonly.contains(r#"id="cron-form" hidden disabled"#));
    assert!(readonly.contains(r#"data-action="save" disabled"#));
    assert!(initial.contains(r#"id="cron-raw" class="gw-panel" open"#));
    assert!(!initial.contains(r#"id="cron-form" hidden disabled"#));
    bus.log.clear();
    let request = post(&revision, "");
    assert_eq!(request.path, route);
    assert!(matches!(
        editor.submit(&request, &mut bus, &session, false),
        Err(Status::Forbidden)
    ));
    assert!(matches!(
        editor.submit(&post(&revision, "action=save"), &mut bus, &session, true),
        Err(Status::Bad)
    ));
    assert!(bus.log.is_empty());

    bus.failure = "exec";
    let response = editor.submit(&request, &mut bus, &session, true).unwrap();
    let answer = parse(std::str::from_utf8(&response.body).unwrap()).unwrap();
    assert_eq!(answer.get("text"), Some(&string("# A\n# & B\n")));
    assert_eq!(answer.get("reloaded"), Some(&Json::Bool(false)));
    assert_eq!(
        bus.log,
        ["file.read", "file.write", "file.read", "file.exec"]
    );
    let after = rendered(&mut bus, true);
    let next = attr(&after, "data-revision");
    assert_ne!(next, revision);
    assert_eq!(answer.get("revision"), Some(&string(&next)));
    assert!(after.contains("# &amp; B\n"));

    bus.log.clear();
    assert!(matches!(
        editor.submit(&request, &mut bus, &session, true),
        Err(Status::Bad)
    ));
    assert_eq!(bus.log, ["file.read"]);
    bus.log.clear();
    bus.failure = "";
    let response = editor
        .submit(&post(&next, ""), &mut bus, &session, true)
        .unwrap();
    let answer = parse(std::str::from_utf8(&response.body).unwrap()).unwrap();
    assert_eq!(answer.get("reloaded"), Some(&Json::Bool(true)));
    assert_eq!(
        bus.log,
        ["file.read", "file.write", "file.read", "file.exec"]
    );
}
