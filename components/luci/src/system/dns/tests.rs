use super::*;
use owrt_ubus::json::parse;

fn data(s: &str) -> Json {
    parse(s).unwrap()
}

fn fixture() -> Config {
    Config{dnssec:false,no_sets:false,rows:Rows::new(data(r#"{
        "main":{".name":"main",".index":0,".type":"dnsmasq","domain":"untouched.test"},
        "other":{".name":"other",".index":1,".type":"dhcp","interface":"lan"},
        "host":{".name":"host",".index":2,".type":"domain","name":"a.test","ip":"192.0.2.1","vendor":"private"},
        "raw":{".name":"raw",".index":3,".type":"dnsrr","rrname":"a.test","rrnumber":"16","hexdata":"04:00:0a:0d:ff"},
        "svc":{".name":"svc",".index":4,".type":"dnsrr","rrname":"x.test","rrnumber":"65","hexdata":"00010000010003026832"}
    }"#)).unwrap()}
}

#[test]
fn projection_only_exposes_editable_records() {
    let c = fixture();
    let shown = records::projection(&c);
    assert_eq!(members(&shown).len(), 3);
    assert!(shown.get("main").is_none());
    assert!(shown.get("other").is_none());
    assert!(shown.get("host").unwrap().get("vendor").is_none());
    assert_eq!(
        text(shown.get("svc").unwrap(), "_svc_params"),
        Some("alpn=h2")
    );
    assert_eq!(
        text(shown.get("raw").unwrap(), "hexdata"),
        Some("04 00 0a 0d ff ")
    );
}

#[test]
fn unrelated_edits_keep_binary_data_including_hidden_line_breaks() {
    let c = fixture();
    let cmd = data(
        r#"[[],null,["edit","raw",{"rrname":"b.test","rrnumber":"16","_hexdata":"\u0004\u0000ÿ"}]]"#,
    );
    let journal = c.plan(&cmd).unwrap();
    assert_eq!(journal.updates.len(), 1);
    let update = &journal.updates[0].delta;
    assert!(update.remove.is_empty());
    assert_eq!(update.set, [("rrname".to_owned(), string("b.test"))]);
}

#[test]
fn one_wire_update_not_a_writer_per_field() {
    let c = fixture();
    for (op, expected) in [
        (
            r#"[[],null,["edit","raw",{"rrname":"a.test","rrnumber":"16","_hexdata":"Test"}]]"#,
            "54657374",
        ),
        (
            r#"[[],null,["edit","svc",{"rrname":"x.test","rrnumber":"65","_svc_priority":"1","_svc_target":"svc.test.","_svc_params":"alpn=h2"}]]"#,
            "00010373766304746573740000010003026832",
        ),
    ] {
        let plan = c.plan(&data(op)).unwrap();
        assert_eq!(
            plan.updates[0].delta.set,
            [("hexdata".to_owned(), string(expected))]
        );
    }
}

#[test]
fn reject_unrelated_edits_before_staging() {
    let c = fixture();
    for bad in [
        r#"[[],null,["edit","other",{"name":"b.test","ip":"192.0.2.2"}]]"#,
        r#"[[],null,["add","dnsmasq",{}]]"#,
        r#"[[],null,["edit","host",{"name":"b.test","ip":"192.0.2.2","vendor":"overwritten"}]]"#,
        r#"[[],null,["edit","svc",{"rrname":"x.test","rrnumber":"65","_svc_priority":"0","_svc_target":"svc.test.","_svc_params":"alpn=h2"}]]"#,
        r#"[[],null,["edit","raw",{"rrname":"x.test","rrnumber":"1","_hexdata":"测试"}]]"#,
        r#"[[],{},["remove","main"]]"#,
        r#"[[],{},["instance","other"]]"#,
        r#"[[["host","raw",false]],null,["edit","host",{"name":"b.test","ip":"192.0.2.2"}]]"#,
        r#"[[],{"main":{}},["edit","host",{"name":"b.test","ip":"192.0.2.2"}]]"#,
    ] {
        assert!(matches!(c.plan(&data(bad)), Err(Status::Bad)), "{bad}");
    }
}
// Cartesian product executed through the installed validation and
// view/network/dns modules from both roots; include the error category.
#[test]
fn original_upstream_parser() {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut count = 0;
    for domain in [
        "",
        "/#/",
        "//",
        "/site.test/",
        "/a.test/*.b/",
        "/wrong-/",
        "/x_y/",
        "/_x/",
        "/.example.org/",
        "/foo//bar/",
    ] {
        for host in [
            "",
            "192.0.2.1",
            "1.2.3.004",
            "255.256.0.1",
            "2001:db8::1",
            "fe80::1%lan0",
            "::ffff:192.0.002.1",
            "2001:DB8::1",
            "::1:2:3:4:5:6:7",
            "#",
        ] {
            for port in ["", "#0", "#53", "#65535", "#65536", "#-1", "#00000080", "#"] {
                for binding in [
                    "",
                    "@192.0.2.2",
                    "@192.0.2.2@eth0#53",
                    "@::2",
                    "@::1@lan#65536",
                    "@eth0",
                    "@::1%lan",
                ] {
                    let value = format!("{domain}{host}{port}{binding}");
                    let verdict = super::super::check::dns::invalid("dnsmasq", "server", &value);
                    count += usize::from(verdict.is_none());
                    hash.update(verdict.unwrap_or("pass"));
                    hash.update(b"\n");
                }
            }
        }
    }
    assert_eq!(count, 504);
    assert_eq!(
        crate::staging::hex(&hash.finalize()),
        "2168d433875da952867347e33d1debb11f80946b2f73721f26813a235c9f3e57"
    );
}
