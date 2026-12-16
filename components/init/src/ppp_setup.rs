//! Translate generic PPP settings into a netifd launch notification, not a local process.
use crate::{dhcp_setup::scalar, proto_notify};
use owrt_ubus::{
    BlobBuf,
    json::{self, Json},
};
use std::{
    ffi::OsString,
    io::{self, Read as _},
    os::unix::ffi::OsStrExt as _,
    path::Path,
};

pub(super) const ACTION: &str = "--ppp-setup";

struct Context<'a> {
    interface: &'a [u8],
    protocol: &'a [u8],
    local_ip: &'a [u8],
    autoipv6: &'a [u8],
    mtu: &'a [u8],
    connect: &'a [u8],
    disconnect: &'a [u8],
    wrapper_args: &'a [Vec<u8>],
    has_ipv6: bool,
}

fn number(bytes: &[u8]) -> Option<i64> {
    std::str::from_utf8(bytes).ok()?.trim().parse().ok()
}

fn words(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|byte| matches!(byte, b' ' | b'\t' | b'\n'))
        .filter(|word| !word.is_empty())
}

fn choose<'a>(override_value: &'a [u8], configured: &'a [u8]) -> &'a [u8] {
    if override_value.is_empty() {
        configured
    } else {
        override_value
    }
}

fn dispatch(ctx: &Context<'_>, raw: &[u8], notify: impl FnOnce(&BlobBuf) -> u8) -> io::Result<u8> {
    let conf =
        json::parse_bytes(if raw.is_empty() { b"{}" } else { raw }).map_err(io::Error::other)?;
    if !matches!(conf, Json::Object(_)) {
        return Err(io::Error::other(
            "PPP setup configuration must be an object",
        ));
    }
    let get = |key| scalar(conf.get(key));
    let name = get("pppname");
    let default_name = [choose(ctx.protocol, b"ppp"), b"-", ctx.interface].concat();
    let mut argv: Vec<Vec<u8>> = [
        b"/usr/sbin/pppd".as_slice(),
        b"nodetach",
        b"ipparam",
        ctx.interface,
        b"ifname",
        choose(&name, &default_name),
    ]
    .into_iter()
    .map(<[u8]>::to_vec)
    .collect();
    if !ctx.local_ip.is_empty() {
        argv.push([ctx.local_ip, b":"].concat());
    }
    let keepalive = get("keepalive");
    let keepalive = choose(&keepalive, b"5 1");
    let separator = |byte: &u8| matches!(byte, b',' | b' ');
    let failure = keepalive.split(separator).next().unwrap_or_default();
    if !failure.is_empty() && number(failure).is_none_or(|n| n >= 1) {
        let interval = keepalive
            .rsplit(separator)
            .next()
            .filter(|v| *v != keepalive)
            .unwrap_or(b"5");
        argv.push(b"lcp-echo-interval".to_vec());
        argv.extend(words(interval).map(<[u8]>::to_vec));
        argv.push(b"lcp-echo-failure".to_vec());
        argv.extend(words(failure).map(<[u8]>::to_vec));
        if number(&get("keepalive_adaptive")).is_none_or(|n| n >= 1) {
            argv.push(b"lcp-echo-adaptive".to_vec());
        }
    }

    let ipv6 = get("ipv6");
    let ipv6 = if ctx.has_ipv6 { ipv6.as_ref() } else { b"0" };
    let auto = if matches!(ipv6, b"" | b"auto") {
        b"1"
    } else {
        ctx.autoipv6
    };
    if ipv6 != b"0" {
        argv.push(b"+ipv6".to_vec());
    }
    let mut set = |key: &[u8], value: &[u8]| {
        if !value.is_empty() {
            let assignment = [key, b"=", value].concat();
            argv.push(b"set".to_vec());
            argv.extend(words(&assignment).map(<[u8]>::to_vec));
        }
    };
    if !auto.is_empty() {
        set(b"AUTOIPV6", b"1");
    }
    if auto == b"1" {
        set(b"REQPREFIX", &get("reqprefix"));
        if get("norelease").as_ref() == b"1" {
            set(b"NORELEASE", b"1");
        }
    }
    set(b"IP6TABLE", &get("ip6table"));
    set(b"PEERDNS", &get("peerdns"));
    if get("sourcefilter").as_ref() == b"0" {
        set(b"NOSOURCEFILTER", b"1");
    }
    if get("delegate").as_ref() == b"0" {
        set(b"DELEGATE", b"0");
    }

    argv.extend([b"nodefaultroute".to_vec(), b"usepeerdns".to_vec()]);
    let demand = get("demand");
    if number(&demand).is_some_and(|n| n > 0) {
        argv.extend(
            [
                b"precompiled-active-filter".as_slice(),
                b"/etc/ppp/filter",
                b"demand",
                b"idle",
            ]
            .map(<[u8]>::to_vec),
        );
        argv.extend(words(&demand).map(<[u8]>::to_vec));
    }
    let persist = get("persist");
    let mut default_maxfail = b"1";
    if !persist.is_empty() {
        if number(&persist).is_some_and(|n| n < 1) {
            argv.push(b"nopersist".to_vec());
        } else {
            argv.push(b"persist".to_vec());
            default_maxfail = b"0";
        }
    }
    argv.push(b"maxfail".to_vec());
    argv.extend(words(choose(&get("maxfail"), default_maxfail)).map(<[u8]>::to_vec));
    let mut pair = |key: &[u8], value: &[u8]| {
        argv.extend([key.to_vec(), value.to_vec()]);
    };
    let holdoff = get("holdoff");
    if !holdoff.is_empty() {
        pair(b"holdoff", &holdoff);
    }
    let user = get("username");
    if !user.is_empty() {
        pair(b"user", &user);
        pair(b"password", &get("password"));
    }
    let connect = get("connect");
    let connect = choose(ctx.connect, &connect);
    if !connect.is_empty() {
        pair(b"connect", connect);
    }
    let disconnect = get("disconnect");
    let disconnect = choose(ctx.disconnect, &disconnect);
    if !disconnect.is_empty() {
        pair(b"disconnect", disconnect);
    }
    pair(b"ip-up-script", b"/lib/netifd/ppp-up");
    if ipv6 != b"0" {
        pair(b"ipv6-up-script", b"/lib/netifd/ppp6-up");
    }
    pair(b"ip-down-script", b"/lib/netifd/ppp-down");
    if ipv6 != b"0" {
        pair(b"ipv6-down-script", b"/lib/netifd/ppp-down");
    }
    let mtu = get("mtu");
    let mtu = choose(ctx.mtu, &mtu);
    if !mtu.is_empty() {
        argv.push(b"mtu".to_vec());
        argv.extend(words(mtu).map(<[u8]>::to_vec));
        argv.push(b"mru".to_vec());
        argv.extend(words(mtu).map(<[u8]>::to_vec));
    }
    argv.extend_from_slice(ctx.wrapper_args);
    argv.extend(words(&get("pppd_options")).map(<[u8]>::to_vec));
    Ok(notify(&proto_notify::launch(ctx.interface, &argv, None)?))
}

pub(super) fn run(args: impl IntoIterator<Item = OsString>) -> io::Result<u8> {
    let mut args = args.into_iter();
    let (
        Some(interface),
        Some(protocol),
        Some(local_ip),
        Some(autoipv6),
        Some(mtu),
        Some(connect),
        Some(disconnect),
    ) = (
        args.next(),
        args.next(),
        args.next(),
        args.next(),
        args.next(),
        args.next(),
        args.next(),
    )
    else {
        return Err(io::Error::other("incomplete PPP setup invocation"));
    };
    let mut raw = Vec::new();
    let limit = owrt_ubus::msg::MAX_MSGLEN;
    io::stdin()
        .lock()
        .take(limit as u64 + 1)
        .read_to_end(&mut raw)?;
    if raw.len() > limit {
        return Err(io::Error::other(
            "PPP setup configuration exceeds ubus limit",
        ));
    }
    let wrapper_args = args.map(OsString::into_encoded_bytes).collect::<Vec<_>>();
    dispatch(
        &Context {
            interface: interface.as_bytes(),
            protocol: protocol.as_bytes(),
            local_ip: local_ip.as_bytes(),
            autoipv6: autoipv6.as_bytes(),
            mtu: mtu.as_bytes(),
            connect: connect.as_bytes(),
            disconnect: disconnect.as_bytes(),
            wrapper_args: &wrapper_args,
            has_ipv6: Path::new("/proc/sys/net/ipv6").exists(),
        },
        &raw,
        |body| proto_notify::send("PPP", body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::convert;

    const V4_SCRIPTS: &str = "ip-up-script|/lib/netifd/ppp-up|ip-down-script|/lib/netifd/ppp-down";
    const V6_SCRIPTS: &str = "ip-up-script|/lib/netifd/ppp-up|ipv6-up-script|/lib/netifd/ppp6-up|ip-down-script|/lib/netifd/ppp-down|ipv6-down-script|/lib/netifd/ppp-down";
    const HEAD: &str = "/usr/sbin/pppd|nodetach|ipparam|synthetic|ifname";
    const KEEPALIVE: &str = "lcp-echo-interval|1|lcp-echo-failure|5|lcp-echo-adaptive";
    const IPV6: &str = "+ipv6|set|AUTOIPV6=1";
    const BASE: &str = "nodefaultroute|usepeerdns";
    const FULL: &[u8] = br#"{"ip6table":"9","demand":15,"keepalive":"3,7","keepalive_adaptive":0,"username":"example synthetic","password":"fixture dummy","pppd_options":"debug noauth","pppname":"testppp","reqprefix":"56:a","persist":1,"holdoff":13,"peerdns":0,"sourcefilter":0,"delegate":0,"norelease":1,"mtu":1492,"connect":"dummy script","disconnect":"dummy stop"}"#;

    fn context(wrapper_args: &[Vec<u8>]) -> Context<'_> {
        Context {
            interface: b"synthetic",
            protocol: b"ppp",
            local_ip: b"",
            autoipv6: b"",
            mtu: b"",
            connect: b"",
            disconnect: b"",
            wrapper_args,
            has_ipv6: true,
        }
    }

    fn assert_wire(ctx: &Context<'_>, raw: &[u8], command: &str, status: u8) {
        let expected = Json::Object(vec![
            ("action".into(), Json::Int(1)),
            (
                "command".into(),
                Json::Array(command.split('|').map(|s| Json::Str(s.into())).collect()),
            ),
            ("interface".into(), Json::Str("synthetic".into())),
        ]);
        assert_eq!(
            dispatch(ctx, raw, |body| {
                assert_eq!(convert::fields_to_json(body.payload()).unwrap(), expected);
                status
            })
            .unwrap(),
            status
        );
    }

    #[test]
    fn exact_dual_baseline_command_and_return_status() {
        let wrapper = [b"mock tty".to_vec()];
        let ctx = context(&wrapper);
        let cases: &[(&[u8], String, u8)] = &[
            (b"{}", format!("{HEAD}|ppp-synthetic|{KEEPALIVE}|{IPV6}|{BASE}|maxfail|1|{V6_SCRIPTS}|mock tty"), 0),
            (FULL, format!("{HEAD}|testppp|lcp-echo-interval|7|lcp-echo-failure|3|{IPV6}|set|REQPREFIX=56:a|set|NORELEASE=1|set|IP6TABLE=9|set|PEERDNS=0|set|NOSOURCEFILTER=1|set|DELEGATE=0|{BASE}|precompiled-active-filter|/etc/ppp/filter|demand|idle|15|persist|maxfail|0|holdoff|13|user|example synthetic|password|fixture dummy|connect|dummy script|disconnect|dummy stop|{V6_SCRIPTS}|mtu|1492|mru|1492|mock tty|debug|noauth"), 0),
            (br#"{"ipv6":0,"reqprefix":"56","norelease":1,"mtu":1400}"#, format!("{HEAD}|ppp-synthetic|{KEEPALIVE}|{BASE}|maxfail|1|{V4_SCRIPTS}|mtu|1400|mru|1400|mock tty"), 0),
            (br#"{"keepalive":"2","maxfail":8}"#, format!("{HEAD}|ppp-synthetic|lcp-echo-interval|5|lcp-echo-failure|2|lcp-echo-adaptive|{IPV6}|{BASE}|maxfail|8|{V6_SCRIPTS}|mock tty"), 0),
            (br#"{"persist":0,"demand":5,"holdoff":0}"#, format!("{HEAD}|ppp-synthetic|{KEEPALIVE}|{IPV6}|{BASE}|precompiled-active-filter|/etc/ppp/filter|demand|idle|5|nopersist|maxfail|1|holdoff|0|{V6_SCRIPTS}|mock tty"), 0),
            (br#"{"pppname":"dummy alias","pppd_options":"debug\tnoauth","username":"fixture name","password":""}"#, format!("{HEAD}|dummy alias|{KEEPALIVE}|{IPV6}|{BASE}|maxfail|1|user|fixture name|password||{V6_SCRIPTS}|mock tty|debug|noauth"), 0),
            (br#"{"ipv6":"1","keepalive":"0 9","norelease":1}"#, format!("{HEAD}|ppp-synthetic|+ipv6|{BASE}|maxfail|1|{V6_SCRIPTS}|mock tty"), 7),
        ];
        for (raw, expected, status) in cases {
            assert_wire(&ctx, raw, expected, *status);
        }
    }

    #[test]
    fn preserves_wrapper_overrides_and_does_not_expand_paths() {
        let wrapper = [
            b"plugin".to_vec(),
            b"pppoe.so".to_vec(),
            b"nic-eth test".to_vec(),
        ];
        let ctx = Context {
            protocol: b"pppoe",
            local_ip: b"192.0.2.7",
            mtu: b"1492",
            connect: b"inert connect",
            disconnect: b"inert disconnect",
            has_ipv6: false,
            ..context(&wrapper)
        };
        assert_wire(&ctx, br#"{"mtu":1200,"ipv6":"auto","connect":"ignored","disconnect":"ignored","pppd_options":"debug *"}"#,
            &format!("{HEAD}|pppoe-synthetic|192.0.2.7:|{KEEPALIVE}|{BASE}|maxfail|1|connect|inert connect|disconnect|inert disconnect|{V4_SCRIPTS}|mtu|1492|mru|1492|plugin|pppoe.so|nic-eth test|debug|*"), 255);
    }

    #[test]
    fn malformed_requests_do_not_notify() {
        let ctx = context(&[]);
        for raw in [
            b"[".as_slice(),
            b"null",
            br#"{"username":"fixture\u0000name"}"#,
        ] {
            assert!(dispatch(&ctx, raw, |_| panic!("unexpected notification")).is_err());
        }
        let oversized = format!(
            r#"{{"username":"{}"}}"#,
            "x".repeat(owrt_ubus::msg::MAX_MSGLEN)
        );
        assert!(
            dispatch(&ctx, oversized.as_bytes(), |_| panic!(
                "oversized notification"
            ))
            .is_err()
        );
        assert!(run(Vec::new()).is_err());
    }
}
