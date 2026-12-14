//! Public library contracts independent of the external differential harness.
#![cfg(feature = "validation")]
#![forbid(unsafe_code)]
use owrt_uci::validate::{check, Field, Kind, Needs, Origin, Rule, Syntax};
use owrt_uci::{parse, Context};

#[test]
fn classification_includes_release_quirks_not_just_truth() {
    use Kind::*;
    for (expression, value, expected) in [
        ("bool", "EnAbLeD", Some(Bool)),
        ("0x1.8p2", "6", Some(Number)),
        ("and(integer,string)", "1", Some(String)),
        ("or(integer,string)", "1", Some(Number)),
        ("not(bool)", "2", None),
        ("and(string,not(bool))", "2", Some(String)),
        ("or(and(integer,bool),not(bool))", "2", Some(Number)),
        ("list(neg(port))", "!1\t2", Some(Number)),
        ("list(list(port))", "12 30 bad", None),
        ("neg(integer)", "!  012", Some(Number)),
        ("list(integer)", "1\n2", None),
        ("integer", "09", None),
        ("integer(10)", "09", Some(Number)),
        ("integer(1)", "1", None),
        ("integer(37)", "1", None),
        ("integer", "+1", None),
        ("range(2,2)", "4294967298", Some(Number)),
        ("range(-1,-1)", "9223372036854775808", Some(Number)),
        ("ufloat", "-0.5", Some(Number)),
        ("ufloat", "2147483648", Some(Number)),
        ("hexstring(2,4)", "abc", None),
        ("string(3,3)", "汉", Some(String)),
        ("portrange", "65535-65535", Some(String)),
        ("portrange", "1-0", None),
        ("cidr6", "2001:db8::/129", None),
        ("cidr6", "2001:db8::/", Some(String)),
        ("netmask4", "255.255.128.0", Some(String)),
        ("netmask6", "ffff:ff00::", Some(String)),
        ("netmask6", "ffff:f000::", None),
        ("ipmask", "192.0.2.1/ffff::", None),
        ("macaddr", "00:01:002:03:04:05", Some(String)),
        ("wpakey", "1234567", None),
        ("wepkey", "s:12345", Some(String)),
        ("phonedigit", "*#1!.", Some(String)),
        (r"'a\,b'", "a,b", Some(String)),
        ("'x'", "x'", Some(String)),
        ("string", "", None),
    ] {
        assert_eq!(
            check(expression.as_bytes(), value.as_bytes()),
            Ok(expected),
            "{expression} {value}"
        );
    }
    assert_eq!(check(b"string", b"before\0after"), Ok(None));
    assert_eq!(check(b"string", b"\xff"), Ok(Some(String)));
}

#[test]
fn capabilities_are_static_and_effects_are_short_circuited() {
    let source = b"or(string,not(uci('other','@zone')),file)";
    let compiled = Rule::compile(source).unwrap();
    let both = Needs {
        configuration: true,
        system: true,
    };
    assert_eq!(compiled.needs(), both);
    assert_eq!(compiled.validate_pure(b"yes"), Err(both));
    let mut ctx = Context::new();
    assert_eq!(compiled.validate_in(b"yes", &mut ctx), Some(Kind::String));
    assert!(ctx.root.is_empty());
    assert!(ctx.err.is_none());

    assert_eq!(
        check(b"regex('[[:digit:]]+')", b"123"),
        Ok(Some(Kind::String))
    );
    assert_eq!(check(b"regex('a|b')", b"ax"), Ok(Some(Kind::String)));
    assert_eq!(check(b"regex('[')", b"x"), Ok(None));
    assert_eq!(check(b"file", b"/dev/null"), Ok(None));
    assert_eq!(check(b"directory", b"/dev"), Ok(Some(Kind::String)));
    assert_eq!(check(b"device", b"/dev/null"), Ok(Some(Kind::String)));
}

#[test]
fn uci_uses_a_borrowed_snapshot_and_exact_byte_membership() {
    let mut ctx = Context::new();
    let mut input = &b"config zone one\n option title x\n list devices lan\n list devices wan\nconfig zone two\n option title y\nconfig other three\n option title z\n"[..];
    parse::import(&mut ctx, &mut input, Some("fw"), None, true).unwrap();
    for (program, value, selected) in [
        ("uci('fw','one','title')", "x", true),
        ("uci('fw','one','title')", "y", false),
        ("uci('fw','one')", "one", false),
        ("uci('fw','@zone')", "two", true),
        ("uci('fw','@zone')", "three", false),
        ("uci('fw','@zone','devices')", "wan", true),
        ("uci('fw','@zone','devices')", "WAN", false),
        ("uci('fw','@zone','title')", "y", true),
        ("uci('fw','@zone','title')", "z", false),
        ("uci('fw','@zone','missing')", "x", false),
    ] {
        let rule = Rule::compile(program.as_bytes()).unwrap();
        assert_eq!(
            rule.validate_in(value.as_bytes(), &mut ctx).is_some(),
            selected,
            "{program}"
        );
    }
    assert_eq!(ctx.root.len(), 1);
}

#[test]
fn typed_values_preserve_invalid_list_members_and_hide_defaults_in_debug() {
    let mut ctx = Context::new();
    let mut input = &b"config foo one\n list p ''\n list p bad\n list p 80\n option empty ''\n"[..];
    parse::import(&mut ctx, &mut input, Some("t"), None, true).unwrap();
    let section = Some(&ctx.root[0].sections[0]);
    let field = Field::parse(b"p:port:42").unwrap();
    let values: Vec<_> = field
        .values(section)
        .map(|v| (v.origin(), v.bytes(), v.result()))
        .collect();
    assert_eq!(
        values,
        [
            (Origin::List(0), Some(b"bad".as_slice()), Ok(None)),
            (
                Origin::List(1),
                Some(b"80".as_slice()),
                Ok(Some(Kind::Number))
            )
        ]
    );
    let field = Field::parse(b"empty:unknown:secret-marker").unwrap();
    assert_eq!(field.description(), Some(("empty", "unknown")));
    let v = field.values(section).next().unwrap();
    assert_eq!(v.origin(), Origin::Default);
    assert_eq!(v.result(), Err(Syntax::Function));
    assert_eq!(v.conversion(), Some(Kind::String));
    assert_eq!(v.bytes(), Some(b"secret-marker".as_slice()));
    assert!(!format!("{field:?} {v:?}").contains("secret-marker"));
    let rule = Rule::compile(b"'other-secret'").unwrap();
    assert!(!format!("{rule:?}").contains("other-secret"));
}

#[test]
fn tuple_grammar_preserves_escaped_colons_and_legacy_cursor() {
    let field = Field::parse(br"key:regex('x\:y'):a\:b:ignored").unwrap();
    assert_eq!(field.description(), Some(("key", r"regex('x\:y')")));
    assert_eq!(field.default_value(), Some(br"a\:b".as_slice()));
    assert_eq!(Field::parse(b"a::b").unwrap().expression(), b":b");
    assert_eq!(Field::parse(b"a:").unwrap().expression(), b"");
    assert_eq!(
        Field::parse(b"a:bool:").unwrap().default_value(),
        Some(b"".as_slice())
    );
    assert!(Field::parse(b"broken").is_none());
    assert!(Field::parse(b"k:a\0b").is_none());
}

#[test]
fn syntax_and_limit_bound_both_walks() {
    let chain = |depth| format!("{}bool{}", "not(".repeat(depth), ")".repeat(depth));
    assert_eq!(check(chain(29).as_bytes(), b"yes"), Ok(None));
    assert_eq!(check(chain(30).as_bytes(), b"yes"), Err(Syntax::TooLong));
    assert_eq!(check(b"nonsense", b""), Ok(None));
    assert_eq!(check(b"bool\0a", b"1"), Err(Syntax::Nul));
    assert_eq!(check(b"or(bool,unknown)", b"1"), Err(Syntax::Function));
    assert_eq!(check(b" ", b"1"), Err(Syntax::End));
    assert_eq!(check(b"'x", b"1"), Err(Syntax::Unterminated));
    assert_eq!(check(b"1x", b"1"), Err(Syntax::Separator));
    assert_eq!(check(b"bool string", b"1"), Err(Syntax::Call));
    assert_eq!(check(b"or(bool", b"1"), Ok(None));
    assert_eq!(check(b"or(,bool,)", b"1"), Ok(Some(Kind::Bool)));
}

#[test]
fn bounded_boolean_language_preserves_last_visited_classification() {
    // Enumerate all unary NOT / binary AND,OR trees of depth <=2 on
    // four leaves, not just tautological true/false cases. Derive each
    // tree's truth and last successful visited leaf independently of the
    // parser. A failed arm can still have classified the value.
    for (value, boolean, integer, literal) in [
        ("1", true, true, true),
        ("0", true, true, false),
        ("yes", true, false, false),
        ("20", false, true, false),
        ("text", false, false, false),
        ("08", false, false, false),
    ] {
        let leaves = vec![
            ("bool".to_string(), boolean, boolean.then_some(Kind::Bool)),
            ("integer".into(), integer, integer.then_some(Kind::Number)),
            ("'1'".into(), literal, literal.then_some(Kind::String)),
            ("string".into(), true, Some(Kind::String)),
        ];
        let mut trees = leaves.clone();
        for _ in 0..2 {
            let mut next = leaves.clone();
            for (a, ta, ka) in &trees {
                next.push((format!("not({a})"), !*ta, *ka));
                for (b, tb, kb) in &trees {
                    next.push((
                        format!("and({a},{b})"),
                        *ta && *tb,
                        if *ta { kb.or(*ka) } else { *ka },
                    ));
                    next.push((
                        format!("or({a},{b})"),
                        *ta || *tb,
                        if *ta { *ka } else { kb.or(*ka) },
                    ));
                }
            }
            trees = next;
        }
        assert_eq!(trees.len(), 3244);
        for (text, truth, tag) in trees {
            let expected = if truth { tag } else { None };
            assert_eq!(
                check(text.as_bytes(), value.as_bytes()),
                Ok(expected),
                "{text}, {value}"
            );
        }
    }
}

#[test]
fn bounded_mutations_are_deterministic_and_do_not_escape_pure_mode() {
    let mut seed = 0x63ac_ac1du32;
    let mut draw = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    let alphabet = b"'\0\",()09\\ \t:\xff";
    let template = b"or(and(string,not(bool)),list(range(0,100)))";
    for _ in 0..8192 {
        let mut input = *template;
        for _ in 0..=draw() % 5 {
            input[draw() % template.len()] = alphabet[draw() % alphabet.len()];
        }
        let evaluate = || Rule::compile(&input).map(|r| r.validate_pure(b"1 0"));
        assert_eq!(evaluate(), evaluate());
        if let Some(field) = Field::parse(&input) {
            assert!(field.name().len() + field.expression().len() < input.len());
        }
    }
}

#[test]
fn whitespace_only_arguments_are_not_an_eof() {
    for label in [b"or( )".as_slice(), b" ,bool", b"or(1, ,2)", b"min(  )"] {
        assert_eq!(check(label, b"1"), Err(Syntax::Function));
    }
    assert_eq!(check(b"bool, ", b"v"), Err(Syntax::End));
    assert_eq!(check(b"string(1,2)\x0b", b"123"), Ok(None));
}

#[test]
fn legacy_registration_is_not_the_executable_rule() {
    let field = Field::parse(br#"proto:or("tcp", "udp"):udp"#).unwrap();
    let (name, value) = field.registered_description().unwrap();
    assert_eq!(name, "proto");
    assert_eq!(value, "or(tcp, udp)");
    assert_eq!(field.description().unwrap().1, r#"or("tcp", "udp")"#);
    assert_eq!(check(field.expression(), b"udp"), Ok(Some(Kind::String)));
    let field = Field::parse(b"enabled:bool:1").unwrap();
    assert!(matches!(
        field.registered_description().unwrap().1,
        std::borrow::Cow::Borrowed("bool")
    ));
}
