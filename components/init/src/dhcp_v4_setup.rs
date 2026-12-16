//! Send structured DHCPv4 launch arguments through netifd; do not start a child.
use crate::{
    dhcp_client_id,
    dhcp_setup::{self, add, append, each_string, scalar, serialize},
    dhcp_vendor, proto_notify,
};
use owrt_ubus::BlobBuf;
use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

pub const ACTION: &str = "--dhcpv4-setup";

fn pair(argv: &mut Vec<Vec<u8>>, option: &[u8], value: &[u8]) {
    append(argv, option);
    append(argv, value);
}

fn hostname() -> Vec<u8> {
    let mut bytes = std::fs::read("/proc/sys/kernel/hostname").unwrap_or_default();
    bytes.truncate(
        bytes
            .iter()
            .rposition(|byte| *byte != b'\n')
            .map_or(0, |index| index + 1),
    );
    bytes
}

fn dispatch(
    [interface, device, raw]: [&[u8]; 3],
    duid: impl FnOnce() -> Option<Vec<u8>>,
    hostname: impl FnOnce() -> Vec<u8>,
    has_6rd: impl FnOnce() -> bool,
    mut warn: impl FnMut(&[u8]),
    notify: impl FnOnce(&BlobBuf) -> u8,
) -> io::Result<u8> {
    if interface.is_empty() || interface.contains(&0) {
        return Err(io::Error::other("missing or invalid DHCPv4 interface"));
    }
    let configuration = dhcp_setup::settings(raw)?;
    let get = |key| scalar(configuration.get(key));
    let equals = |key, value: &[u8]| get(key).as_ref() == value;
    let mut argv: Vec<_> = [
        b"udhcpc".as_slice(),
        b"-p",
        &[b"/var/run/udhcpc-", device, b".pid"].concat(),
        b"-s",
        b"/lib/netifd/dhcp.script",
        b"-f",
        b"-t",
        b"0",
        b"-i",
        device,
    ]
    .into_iter()
    .map(<[u8]>::to_vec)
    .collect();

    let ip = get("ipaddr");
    if !ip.is_empty() {
        let address = ip.split(|byte| *byte == b'/').next().unwrap_or_default();
        if address.is_empty() {
            return Err(io::Error::other(
                "missing DHCPv4 requested address before prefix",
            ));
        }
        pair(&mut argv, b"-r", address);
    }
    let host = get("hostname");
    let fallback;
    let host = if host.is_empty() {
        fallback = hostname();
        fallback.as_slice()
    } else {
        &host
    };
    if !host.is_empty() && host != b"*" {
        pair(&mut argv, b"-x", &[b"hostname:", host].concat());
    }
    let vendor = get("vendorid");
    let mut send = Vec::new();
    each_string(configuration.get("sendopts"), |value| {
        append(&mut send, value)
    });
    if !vendor.is_empty() || send.iter().any(|option| dhcp_vendor::vendor_option(option)) {
        pair(&mut argv, b"-V", b"");
    }

    let identity = dhcp_client_id::choose(
        dhcp_client_id::Version::V4,
        device,
        &get("sendclientid"),
        &get("clientid"),
        duid,
        |warning| warn(warning.text()),
    );
    match identity.as_slice() {
        b"" => {}
        b"-C" => append(&mut argv, b"-C"),
        bytes => pair(&mut argv, b"-x", &[b"0x3d:", bytes].concat()),
    }
    for (include, flag) in [
        (equals("defaultreqopts", b"0"), b"-o"),
        (equals("broadcast", b"1"), b"-B"),
        (!equals("norelease", b"1"), b"-R"),
    ] {
        if include {
            append(&mut argv, flag);
        }
    }
    each_string(configuration.get("reqopts"), |options| {
        for option in options
            .split(|byte| matches!(byte, b' ' | b'\n' | b'\t'))
            .filter(|part| !part.is_empty())
        {
            pair(&mut argv, b"-O", option);
        }
    });
    for option in send {
        pair(&mut argv, b"-x", &option);
    }
    if !vendor.is_empty() {
        pair(
            &mut argv,
            b"-x",
            &[b"0x3c:", dhcp_vendor::encode(&vendor).as_slice()].concat(),
        );
    }
    if !equals("iface6rd", b"0") && has_6rd() {
        pair(&mut argv, b"-O", b"212");
    }
    if !equals("classlessroute", b"0") {
        pair(&mut argv, b"-O", b"121");
    }

    let mut env = Vec::new();
    for (key, name) in [
        ("iface6rd", b"IFACE6RD=".as_slice()),
        ("zone6rd", b"ZONE6RD="),
        ("zone", b"ZONE="),
        ("mtu6rd", b"MTU6RD="),
        ("customroutes", b"CUSTOMROUTES="),
    ] {
        add(&mut env, name, &get(key));
    }
    if equals("delegate", b"0") {
        append(&mut env, b"IFACE6RD_DELEGATE=0");
    }
    add(&mut env, b"INTERFACE=", interface);
    Ok(notify(&serialize(interface, &argv, &env)?))
}

pub fn run(argv: impl IntoIterator<Item = OsString>) -> io::Result<u8> {
    let [interface, device, configuration]: [OsString; 3] = argv
        .into_iter()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| io::Error::other("expected INTERFACE DEVICE CONFIG"))?;
    dispatch(
        [
            interface.as_bytes(),
            device.as_bytes(),
            configuration.as_bytes(),
        ],
        dhcp_client_id::configured_duid,
        hostname,
        || Path::new("/lib/netifd/proto/6rd.sh").is_file(),
        |message| {
            dhcp_client_id::log_warning(
                dhcp_client_id::Version::V4.tag(),
                device.as_bytes(),
                message,
            )
        },
        |body| proto_notify::send("DHCPv4", body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::{convert, json};

    fn recorded(
        settings: &[u8],
        expected: &[u8],
        warnings: &[&[u8]],
        result: u8,
        capability: bool,
    ) {
        let expected = json::parse_bytes(expected).unwrap();
        let mut observed = Vec::new();
        let mut called = 0;
        assert_eq!(
            dispatch(
                [b"synthetic", b"eth0.35", settings],
                || Some(b"00:04-AA".to_vec()),
                || b"Atlas".to_vec(),
                || capability,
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
            br#"{"action":1,"command":["udhcpc","-p","/var/run/udhcpc-eth0.35.pid","-s","/lib/netifd/dhcp.script","-f","-t","0","-i","eth0.35","-x","hostname:Atlas","-x","0x3d:ff0c93fa560004aa","-R","-O","121"],"env":["INTERFACE=synthetic"],"interface":"synthetic"}"#,
            &[],
            0,
            false,
        );
        recorded(
            br#"{"ipaddr":"192.0.2.17/24","hostname":"Router","clientid":"bad","defaultreqopts":false,"broadcast":true,"norelease":true,"reqopts":"dns 42 dns","iface6rd":"edge","zone6rd":"wan","zone":"origin","mtu6rd":1480,"customroutes":"sample","delegate":false,"vendorid":"Vendor name","sendopts":["23:abcd","23:abcd"],"classlessroute":true}"#,
            br#"{"action":1,"command":["udhcpc","-p","/var/run/udhcpc-eth0.35.pid","-s","/lib/netifd/dhcp.script","-f","-t","0","-i","eth0.35","-r","192.0.2.17","-x","hostname:Router","-V","","-x","0x3d:ff0c93fa560004aa","-o","-B","-O","dns","-O","42","-O","dns","-x","23:abcd","-x","23:abcd","-x","0x3c:56656e646f72206e616d65","-O","121"],"env":["IFACE6RD=edge","ZONE6RD=wan","ZONE=origin","MTU6RD=1480","CUSTOMROUTES=sample","IFACE6RD_DELEGATE=0","INTERFACE=synthetic"],"interface":"synthetic"}"#,
            &[b": ignoring invalid clientid value"],
            0,
            false,
        );
    }

    #[test]
    fn preserves_literal_option_boundaries_and_empty_fields() {
        for (settings, expected, result, capability) in [
            (
                br#"{"sendclientid":"hardware","hostname":"Name Space","sendopts":["vendor:foo bar","23:aa"]}"#.as_slice(),
                br#"{"action":1,"command":["udhcpc","-p","/var/run/udhcpc-eth0.35.pid","-s","/lib/netifd/dhcp.script","-f","-t","0","-i","eth0.35","-x","hostname:Name Space","-V","","-R","-x","vendor:foo bar","-x","23:aa","-O","121"],"env":["INTERFACE=synthetic"],"interface":"synthetic"}"#.as_slice(),
                0,
                false,
            ),
            (
                br#"{"sendclientid":"hardware","hostname":"*","sendopts":["","23:abcd","23:abcd"],"reqopts":"dns ntpsrv 42"}"#,
                br#"{"action":1,"command":["udhcpc","-p","/var/run/udhcpc-eth0.35.pid","-s","/lib/netifd/dhcp.script","-f","-t","0","-i","eth0.35","-R","-O","dns","-O","ntpsrv","-O","42","-x","23:abcd","-x","23:abcd","-O","121"],"env":["INTERFACE=synthetic"],"interface":"synthetic"}"#,
                0,
                false,
            ),
            (
                br#"{"sendclientid":"hardware","sendopts":"23:abcd","hostname":"*"}"#,
                br#"{"action":1,"command":["udhcpc","-p","/var/run/udhcpc-eth0.35.pid","-s","/lib/netifd/dhcp.script","-f","-t","0","-i","eth0.35","-R","-x","23:abcd","-O","212","-O","121"],"env":["INTERFACE=synthetic"],"interface":"synthetic"}"#,
                0,
                true,
            ),
            (
                br#"{"hostname":"","vendorid":"","ipaddr":"","norelease":false,"broadcast":false,"classlessroute":false}"#,
                br#"{"action":1,"command":["udhcpc","-p","/var/run/udhcpc-eth0.35.pid","-s","/lib/netifd/dhcp.script","-f","-t","0","-i","eth0.35","-x","hostname:Atlas","-x","0x3d:ff0c93fa560004aa","-R"],"env":["INTERFACE=synthetic"],"interface":"synthetic"}"#,
                0,
                false,
            ),
            (
                br#"{"sendclientid":"none","hostname":"*","zone":" WAN ","iface6rd":0,"mtu6rd":0}"#,
                br#"{"action":1,"command":["udhcpc","-p","/var/run/udhcpc-eth0.35.pid","-s","/lib/netifd/dhcp.script","-f","-t","0","-i","eth0.35","-C","-R","-O","121"],"env":["IFACE6RD=0","ZONE= WAN ","MTU6RD=0","INTERFACE=synthetic"],"interface":"synthetic"}"#,
                7,
                true,
            ),
        ] {
            recorded(settings, expected, &[], result, capability);
        }
    }

    #[test]
    fn incomplete_or_nul_containing_arguments_do_not_start_a_command() {
        for settings in [
            br#"{"ipaddr":"/24"}"#.as_slice(),
            br#"{"hostname":"bad\u0000data"}"#,
        ] {
            assert!(
                dispatch(
                    [b"synthetic", b"eth0.35", settings],
                    || None,
                    Vec::new,
                    || false,
                    |_| {},
                    |_| panic!("incomplete DHCPv4 setup sent to netifd"),
                )
                .is_err()
            );
        }
    }
}
