//! Check rendering and writer failures without manipulating /etc/config.
use super::{cli, Field};
use crate::{parse, Context};

#[test]
fn shell_output_and_diagnostics_are_independent_byte_streams() {
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(
        cli::run(&[b"validate_data", b"bool", b"TRUE"], &mut out, &mut err).unwrap(),
        0
    );
    assert_eq!(err, b"bool - TRUE = true\n");
    assert!(out.is_empty());
    err.clear();
    assert_eq!(
        cli::run(
            &[b"validate_data", b"list(ports)", b"1"],
            &mut out,
            &mut err
        )
        .unwrap(),
        1
    );
    assert_eq!(out, b"Syntax error, unrecognized function\n");
    assert_eq!(err, b"list(ports) - 1 = false\n");
    out.clear();
    err.clear();
    assert_eq!(
        cli::run(
            &[
                b"validate_data",
                b"network",
                b"switch_vlan",
                b"",
                b"ignored",
                b"ports:list(ports):unused"
            ],
            &mut out,
            &mut err
        )
        .unwrap(),
        0
    );
    assert_eq!(out,br#"json_add_object; json_add_string "package" "network"; json_add_string "type" "switch_vlan"; json_add_object "data"; json_add_string "ports" "list(ports)"; json_close_object; json_close_object; "#);
    assert!(err.is_empty());
    let mut broken = &mut [0u8; 1][..];
    assert!(cli::run(
        &[b"validate_data", b"string", b"value"],
        &mut out,
        &mut broken
    )
    .is_err());
    assert!(cli::run(
        &[b"validate_data", b"pkg", b"type", b"", b"a:bool"],
        &mut broken,
        &mut err
    )
    .is_err());
}

#[test]
fn scalar_list_default_and_compound_number_output() {
    let mut ctx = Context::new();
    let mut input=&b"config test row\n option a \"one'two\"\n list p bad\n list p 7\n option flags TRUE\n option compound '1 2'\n"[..];
    parse::import(&mut ctx, &mut input, Some("pkg"), None, true).unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    for (tuple, valid) in [
        ("a:string", true),
        ("a:port", false),
        ("p:integer", true),
        ("flags:bool", true),
        ("unset:port", true),
        ("missing:integer:abc", true),
        ("compound:list(port)", true),
    ] {
        assert_eq!(
            cli::render(
                &mut out,
                &mut err,
                b"pkg",
                b"row",
                Some(&ctx.root[0].sections[0]),
                Field::parse(tuple.as_bytes()).unwrap()
            )
            .unwrap(),
            valid
        );
    }
    assert_eq!(out,br#"a='one'"'"'two'; unset -v a; p=\ 7; flags=; unset -v unset; missing='abc'; compound='1 2'; "#);
    let diagnostics = String::from_utf8(err).unwrap();
    assert!(diagnostics.contains("pkg.row.p[0]=bad validates as integer with false\npkg.row.p[1]=7 validates as integer with true\n"));
    assert!(diagnostics.contains("pkg.row.unset is unset and defaults to port (null)\n"));
}

#[test]
fn nonidentifiers_and_nonliteral_descriptions_stay_data() {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = cli::run(
        &[
            b"validate_data",
            b"network",
            b"interface",
            b"",
            b"proto:or(\"tcp\",\"udp\")",
            b"alias:regex('end$')",
            b"dir:or(\"two words\",\"other\")",
        ],
        &mut out,
        &mut err,
    )
    .unwrap();
    assert_eq!(code, 0);
    assert!(err.is_empty());
    let text = std::str::from_utf8(&out).unwrap();
    assert!(text.contains(r#"json_add_string "proto" "or("tcp","udp")"; "#));
    assert!(text.contains(r#"json_add_string "alias" "regex('end\$')"; "#));
    assert!(text.contains(r#"json_add_string "dir" "or(\"two words\",\"other\")"; "#));
}
