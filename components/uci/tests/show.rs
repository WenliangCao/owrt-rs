//! Public renderer fixtures from uci 66127cd7 (C6-05), including raw byte values.
use owrt_uci::{parse, show::Show, Context};

#[test]
fn package_indices_are_local_and_include_named_sections_of_each_type() {
    let mut input = &b"config interface 'lan'\n\
        option text \"a''b\xff\"\n\
        list dns 'plain'\nlist dns 'two words'\nlist dns \"x'y\"\n\
        config device\noption name 'br-lan'\n\
        config interface\noption proto 'dhcp'\n\
        config interface 'wan'\n\
        config interface\nlist dns 'foo'\n"[..];
    let mut ctx = Context::new();
    let index = parse::import(&mut ctx, &mut input, Some("net"), None, true)
        .unwrap()
        .unwrap();
    let package = &ctx.root[index];
    let mut show = Show::new(true, b"::");
    let mut out = Vec::new();
    for _ in 0..2 {
        out.clear();
        show.package(&mut out, package);
        assert_eq!(
            out,
            b"net.lan=interface\n\
            net.lan.text='a'\\'''\\''b\xff'\n\
            net.lan.dns='plain'::'two words'::'x'\\''y'\n\
            net.@device[0]=device\nnet.@device[0].name='br-lan'\n\
            net.@interface[1]=interface\nnet.@interface[1].proto='dhcp'\n\
            net.wan=interface\nnet.@interface[3]=interface\nnet.@interface[3].dns='foo'\n"
        );
    }
    out.clear();
    show.section(&mut out, package, &package.sections[2]);
    assert_eq!(
        out,
        b"net.cfg036d96=interface\nnet.cfg036d96.proto='dhcp'\n"
    );
    out.clear();
    show.value(&mut out, &package.sections[0].options[1].value, false);
    assert_eq!(out, b"plain::'two words'::x'y\n");
}
