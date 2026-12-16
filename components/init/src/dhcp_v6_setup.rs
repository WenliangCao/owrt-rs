//! Assemble each provider argument and environment assignment as one byte
//! string. Only netifd may decide to start a client; this module never does.
use crate::{dhcp_client_id, dhcp_oro, dhcp_prefix, proto_notify};
use owrt_ubus::{
    BlobBuf,
    json::{self, Json},
    msg::MAX_MSGLEN,
};
use std::borrow::Cow;
use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStrExt as _;

pub const ACTION: &str = "--dhcpv6-setup";

fn scalar(value: Option<&Json>) -> Cow<'_, [u8]> {
    match value {
        Some(Json::Str(value)) => Cow::Borrowed(value.as_bytes()),
        Some(Json::Bytes(value)) => Cow::Borrowed(value),
        Some(Json::Bool(value)) => Cow::Borrowed(if *value { b"1" } else { b"0" }),
        Some(Json::Int(value)) => Cow::Owned(value.to_string().into_bytes()),
        Some(Json::Float(value)) => Cow::Owned(format!("{value:.6}").into_bytes()),
        _ => Cow::Borrowed(b""),
    }
}

fn each_string(input: Option<&Json>, mut emit: impl FnMut(&[u8])) {
    let mut visit = |value| {
        let bytes = scalar(value);
        if !bytes.is_empty() {
            emit(&bytes);
        }
    };
    match input {
        Some(Json::Array(values)) => values.iter().for_each(|value| visit(Some(value))),
        Some(Json::Object(values)) => values.iter().for_each(|(_, value)| visit(Some(value))),
        _ => visit(input),
    }
}

fn add(values: &mut Vec<Vec<u8>>, prefix: &[u8], value: &[u8]) {
    if !value.is_empty() {
        values.push([prefix, value].concat());
    }
}

fn append(values: &mut Vec<Vec<u8>>, value: &[u8]) {
    values.push(value.to_vec());
}

fn serialize(interface: &[u8], argv: &[Vec<u8>], env: &[Vec<u8>]) -> io::Result<BlobBuf> {
    let mut body = BlobBuf::new();
    body.msg_u32("action", 1);
    for (name, values) in [("command", argv), ("env", env)] {
        let array = body.msg_open_array(name);
        for value in values {
            if value.contains(&0) {
                return Err(io::Error::other("NUL in DHCPv6 command or environment"));
            }
            body.msg_string_bytes("", value);
        }
        body.msg_close(array);
    }
    body.msg_string_bytes("interface", interface);
    if body.payload().len() >= MAX_MSGLEN {
        return Err(io::Error::other("DHCPv6 setup request exceeds ubus limit"));
    }
    Ok(body)
}

fn dispatch(
    [interface, device, raw, ext_encaplimit]: [&[u8]; 4],
    duid: impl FnOnce() -> Option<Vec<u8>>,
    handlers: impl FnOnce() -> io::Result<Json>,
    mut warn: impl FnMut(&[u8]),
    notify: impl FnOnce(&BlobBuf) -> u8,
) -> io::Result<u8> {
    if interface.is_empty() || interface.contains(&0) {
        return Err(io::Error::other("missing or invalid DHCPv6 interface"));
    }
    let configuration =
        json::parse_bytes(if raw.is_empty() { b"{}" } else { raw }).map_err(io::Error::other)?;
    if !matches!(configuration, Json::Object(_)) {
        return Err(io::Error::other("DHCPv6 configuration must be an object"));
    }
    let get = |key| scalar(configuration.get(key));
    let equals = |key, value: &[u8]| get(key).as_ref() == value;
    let mut argv: Vec<_> = [b"odhcp6c".as_slice(), b"-s", b"/lib/netifd/dhcpv6.script"]
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect();

    add(&mut argv, b"-N", &get("reqaddress"));
    if let Some((hint, warned)) = dhcp_prefix::choose(device, &get("reqprefix")) {
        if warned {
            warn(b": ignoring invalid prefix hint");
        }
        add(&mut argv, b"-P", &hint);
    }
    let identity = dhcp_client_id::choose(
        dhcp_client_id::Version::V6,
        device,
        &get("sendclientid"),
        &get("clientid"),
        duid,
        |warning| warn(warning.text()),
    );
    add(&mut argv, b"-c", &identity);

    for (key, trigger, flag) in [
        ("defaultreqopts", b"0", b"-R".as_slice()),
        ("noslaaconly", b"1", b"-S"),
        ("forceprefix", b"1", b"-F"),
        ("norelease", b"1", b"-k"),
        ("strict_rfc7550", b"1", b"--strict-rfc7550"),
        ("noserverunicast", b"1", b"-U"),
        ("noclientfqdn", b"1", b"-f"),
        ("noacceptreconfig", b"1", b"-a"),
    ] {
        if equals(key, trigger) {
            append(&mut argv, flag);
        }
    }

    let mut ifaceid = get("ip6ifaceid");
    if ifaceid.is_empty() {
        ifaceid = get("ifaceid");
    }
    add(&mut argv, b"-i", &ifaceid);
    add(&mut argv, b"-V", &get("vendorclass"));
    add(&mut argv, b"-u", &get("userclass"));
    if equals("keep_ra_dnslifetime", b"1") {
        append(&mut argv, b"-L");
    }
    for (key, flag) in [
        ("skpriority", b"-K"),
        ("ra_holdoff", b"-m"),
        ("verbose", b"-l"),
    ] {
        add(&mut argv, flag, &get(key));
    }
    each_string(configuration.get("sendopts"), |option| {
        add(&mut argv, b"-x", option)
    });
    argv.extend(dhcp_oro::options(&get("reqopts"), handlers)?);
    let timeout = get("soltimeout");
    add(
        &mut argv,
        b"-t",
        if timeout.is_empty() { b"120" } else { &timeout },
    );
    add(&mut argv, b"", device);

    let mut env = Vec::new();
    let mut prefixes = Vec::new();
    each_string(configuration.get("ip6prefix"), |prefix| {
        if !prefixes.is_empty() {
            prefixes.push(b' ');
        }
        prefixes.extend_from_slice(prefix);
    });
    add(&mut env, b"USERPREFIX=", &prefixes);
    for (key, name) in [
        ("iface_dslite", b"IFACE_DSLITE=".as_slice()),
        ("mtu_dslite", b"MTU_DSLITE="),
        ("iface_map", b"IFACE_MAP="),
        ("iface_464xlat", b"IFACE_464XLAT="),
    ] {
        add(&mut env, name, &get(key));
    }
    if equals("delegate", b"0") {
        for name in [
            b"IFACE_DSLITE_DELEGATE=0".as_slice(),
            b"IFACE_MAP_DELEGATE=0",
            b"IFACE_464XLAT_DELEGATE=0",
        ] {
            append(&mut env, name);
        }
    }
    for (key, name) in [
        ("zone_dslite", b"ZONE_DSLITE=".as_slice()),
        ("zone_map", b"ZONE_MAP="),
        ("zone_464xlat", b"ZONE_464XLAT="),
        ("zone", b"ZONE="),
        ("encaplimit_dslite", b"ENCAPLIMIT_DSLITE="),
        ("encaplimit_map", b"ENCAPLIMIT_MAP="),
    ] {
        add(&mut env, name, &get(key));
    }
    // The pinned shell reads this inherited variable, not a JSON option.
    add(&mut env, b"ENCAPLIMIT_464XLAT=", ext_encaplimit);
    if !equals("fakeroutes", b"0") {
        append(&mut env, b"FAKE_ROUTES=1");
    }
    if equals("sourcefilter", b"0") {
        append(&mut env, b"NOSOURCEFILTER=1");
    }
    if equals("extendprefix", b"1") {
        append(&mut env, b"EXTENDPREFIX=1");
    }
    append(
        &mut env,
        if equals("dynamic", b"0") {
            b"DYNAMIC=0"
        } else {
            b"DYNAMIC=1"
        },
    );
    add(&mut env, b"INTERFACE=", interface);
    Ok(notify(&serialize(interface, &argv, &env)?))
}

pub fn run(argv: impl IntoIterator<Item = OsString>) -> io::Result<u8> {
    let [interface, device, configuration, limit]: [OsString; 4] = argv
        .into_iter()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| io::Error::other("expected INTERFACE DEVICE CONFIG ENCAPLIMIT"))?;
    dispatch(
        [
            interface.as_bytes(),
            device.as_bytes(),
            configuration.as_bytes(),
            limit.as_bytes(),
        ],
        dhcp_client_id::configured_duid,
        dhcp_oro::handlers,
        |message| dhcp_client_id::log_warning("dhcpv6", device.as_bytes(), message),
        |body| proto_notify::send("DHCPv6", body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::convert;

    fn recorded(
        settings: &[u8],
        handlers: &[u8],
        expected: &[u8],
        limit: &[u8],
        warnings: &[&[u8]],
        result: u8,
    ) {
        let expected = json::parse_bytes(expected).unwrap();
        let mut observed = Vec::new();
        let mut called = 0;
        assert_eq!(
            dispatch(
                [b"synthetic", b"eth0.35", settings, limit],
                || Some(b"00:04-AA".to_vec()),
                || json::parse_bytes(handlers).map_err(io::Error::other),
                |warning| observed.push(warning.to_vec()),
                |body| {
                    called += 1;
                    assert_eq!(convert::fields_to_json(body.payload()).unwrap(), expected);
                    result
                },
            )
            .unwrap(),
            result
        );
        assert_eq!(called, 1);
        assert_eq!(
            observed.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            warnings
        );
    }

    #[test]
    fn exact_original_default_and_comprehensive_launch_payloads() {
        recorded(
            b"{}",
            b"{}",
            br#"{"action":1,"command":["odhcp6c","-s","/lib/netifd/dhcpv6.script","-P0:0c93fa56","-c0004aa","-t120","eth0.35"],"env":["FAKE_ROUTES=1","DYNAMIC=1","INTERFACE=synthetic"],"interface":"synthetic"}"#,
            b"",
            &[],
            0,
        );
        recorded(
            br#"{"reqaddress":"force","reqprefix":"/56","clientid":"bad","defaultreqopts":false,"noslaaconly":true,"forceprefix":true,"norelease":true,"strict_rfc7550":true,"noserverunicast":true,"noclientfqdn":true,"noacceptreconfig":true,"ifaceid":"eui64","vendorclass":"Vendor","userclass":"User","keep_ra_dnslifetime":true,"skpriority":3,"ra_holdoff":60,"verbose":0,"reqopts":"23 64 23,95","soltimeout":222,"ip6prefix":["2001:db8:1::","2001:db8:2::"],"sendopts":["23:abcd","23:abcd"],"iface_dslite":"x","mtu_dslite":1400,"iface_map":"y","iface_464xlat":"z","delegate":false,"zone_dslite":"a","zone_map":"b","zone_464xlat":"c","zone":"d","encaplimit_map":"ignore","encaplimit_dslite":"12","encaplimit_464xlat":"4","fakeroutes":false,"sourcefilter":false,"extendprefix":true,"dynamic":false}"#,
            br#"{"map":{},"dslite":{}}"#,
            br#"{"action":1,"command":["odhcp6c","-s","/lib/netifd/dhcpv6.script","-Nforce","-P56:0c93fa56","-c0004aa","-R","-S","-F","-k","--strict-rfc7550","-U","-f","-a","-ieui64","-VVendor","-uUser","-L","-K3","-m60","-l0","-x23:abcd","-x23:abcd","-r23","-r64","-r23,95","-r64","-r94","-r95","-r96","-t222","eth0.35"],"env":["USERPREFIX=2001:db8:1:: 2001:db8:2::","IFACE_DSLITE=x","MTU_DSLITE=1400","IFACE_MAP=y","IFACE_464XLAT=z","IFACE_DSLITE_DELEGATE=0","IFACE_MAP_DELEGATE=0","IFACE_464XLAT_DELEGATE=0","ZONE_DSLITE=a","ZONE_MAP=b","ZONE_464XLAT=c","ZONE=d","ENCAPLIMIT_DSLITE=12","ENCAPLIMIT_MAP=ignore","NOSOURCEFILTER=1","EXTENDPREFIX=1","DYNAMIC=0","INTERFACE=synthetic"],"interface":"synthetic"}"#,
            b"",
            &[b": ignoring invalid clientid value"],
            0,
        );
    }

    #[test]
    fn whitespace_stays_in_one_argument_and_original_empty_rules_remain() {
        for (settings, expected, limit, result) in [
            (
                br#"{"reqprefix":"no","sendclientid":"hardware","vendorclass":"Vendor X","userclass":"User\tY","sendopts":["23:foo bar"]}"#.as_slice(),
                br#"{"action":1,"command":["odhcp6c","-s","/lib/netifd/dhcpv6.script","-VVendor X","-uUser\tY","-x23:foo bar","-t120","eth0.35"],"env":["FAKE_ROUTES=1","DYNAMIC=1","INTERFACE=synthetic"],"interface":"synthetic"}"#.as_slice(),
                b"".as_slice(),
                0,
            ),
            (
                br#"{"reqprefix":"no","sendclientid":"hardware","ip6prefix":["","2001:db8:1::","2001:db8:1::"],"sendopts":["","23:abcd","23:abcd"]}"#,
                br#"{"action":1,"command":["odhcp6c","-s","/lib/netifd/dhcpv6.script","-x23:abcd","-x23:abcd","-t120","eth0.35"],"env":["USERPREFIX=2001:db8:1:: 2001:db8:1::","FAKE_ROUTES=1","DYNAMIC=1","INTERFACE=synthetic"],"interface":"synthetic"}"#,
                b"",
                0,
            ),
            (
                br#"{"reqprefix":"no","sendclientid":"hardware","ip6prefix":"2001:db8::","sendopts":"23:abcd"}"#,
                br#"{"action":1,"command":["odhcp6c","-s","/lib/netifd/dhcpv6.script","-x23:abcd","-t120","eth0.35"],"env":["USERPREFIX=2001:db8::","FAKE_ROUTES=1","DYNAMIC=1","INTERFACE=synthetic"],"interface":"synthetic"}"#,
                b"",
                0,
            ),
            (
                br#"{"reqprefix":"no","sendclientid":"hardware","reqaddress":"","vendorclass":"","userclass":"","soltimeout":"","verbose":"","ip6ifaceid":"","ifaceid":"random","mtu_dslite":0}"#,
                br#"{"action":1,"command":["odhcp6c","-s","/lib/netifd/dhcpv6.script","-irandom","-t120","eth0.35"],"env":["MTU_DSLITE=0","FAKE_ROUTES=1","DYNAMIC=1","INTERFACE=synthetic"],"interface":"synthetic"}"#,
                b"",
                0,
            ),
            (
                br#"{"reqprefix":"no","sendclientid":"hardware","fakeroutes":"0","zone":" LAN ","sourcefilter":"0"}"#,
                br#"{"action":1,"command":["odhcp6c","-s","/lib/netifd/dhcpv6.script","-t120","eth0.35"],"env":["ZONE= LAN ","ENCAPLIMIT_464XLAT=4","NOSOURCEFILTER=1","DYNAMIC=1","INTERFACE=synthetic"],"interface":"synthetic"}"#,
                b"4",
                7,
            ),
        ] {
            recorded(settings, b"{}", expected, limit, &[], result);
        }
    }

    #[test]
    fn malformed_payload_does_not_notify_netifd() {
        for settings in [
            br#"{"vendorclass":"bad\u0000data"}"#.as_slice(),
            br#"{"reqopts":"70000"}"#,
            b"[]",
            b"{broken",
        ] {
            assert!(
                dispatch(
                    [b"synthetic", b"eth0.35", settings, b""],
                    || None,
                    || Ok(Json::Null),
                    |_| {},
                    |_| panic!("malformed option sent to netifd"),
                )
                .is_err()
            );
        }
    }
}
