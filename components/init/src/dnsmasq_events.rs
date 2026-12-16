//! Translate dnsmasq's installed lease/event callback into a procd hotplug
//! envelope. A configured user hook still owns its sourced shell context.
use crate::wire::raw_request;
use owrt_ubus::BlobBuf;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

const ENTRY: &str = "/usr/lib/dnsmasq/dhcp-script.sh";
const PUBLISH: &str = "--dnsmasq-publish";

fn field(out: &mut BlobBuf, key: &[u8], value: &OsStr) {
    let mut row = Vec::with_capacity(key.len() + 1 + value.as_encoded_bytes().len());
    row.extend_from_slice(key);
    row.push(b'=');
    row.extend_from_slice(value.as_encoded_bytes());
    out.msg_string_bytes("", &row);
}

fn packet(
    args: &[OsString],
    environment: impl IntoIterator<Item = (OsString, OsString)>,
) -> Option<(&'static str, BlobBuf)> {
    let (object, action, keys): (_, _, &[&[u8]]) = match args.first()?.as_encoded_bytes() {
        b"add" => ("hotplug.dhcp", "add", &[b"MACADDR", b"IPADDR", b"HOSTNAME"]),
        b"del" => (
            "hotplug.dhcp",
            "remove",
            &[b"MACADDR", b"IPADDR", b"HOSTNAME"],
        ),
        b"old" => (
            "hotplug.dhcp",
            "update",
            &[b"MACADDR", b"IPADDR", b"HOSTNAME"],
        ),
        b"arp-add" => ("hotplug.neigh", "add", &[b"MACADDR", b"IPADDR"]),
        b"arp-del" => ("hotplug.neigh", "remove", &[b"MACADDR", b"IPADDR"]),
        b"tftp" => (
            "hotplug.tftp",
            "add",
            &[b"TFTP_SIZE", b"TFTP_ADDR", b"TFTP_PATH"],
        ),
        _ => return None,
    };
    let mut out = BlobBuf::new();
    let arr = out.msg_open_array("env");
    for (name, value) in environment {
        let name = name.as_encoded_bytes();
        if name.starts_with(b"DNSMASQ_") {
            field(&mut out, name, &value);
        }
    }
    for (i, key) in keys.iter().enumerate() {
        if i == 2 && object == "hotplug.dhcp" {
            field(&mut out, b"ACTION", OsStr::new(action));
        }
        if i == 0 && object == "hotplug.tftp" {
            field(&mut out, b"ACTION", OsStr::new(action));
        }
        field(
            &mut out,
            key,
            args.get(i + 1).map_or(OsStr::new(""), OsString::as_os_str),
        );
    }
    if object == "hotplug.neigh" {
        field(&mut out, b"ACTION", OsStr::new(action));
    }
    out.msg_close(arr);
    Some((object, out))
}

fn publish(args: impl Iterator<Item = OsString>) -> io::Result<u8> {
    let args: Vec<_> = args.collect();
    let Some((object, args)) = packet(&args, std::env::vars_os()) else {
        return Ok(1);
    };
    let reply = match raw_request(object, "call", &args) {
        Ok(reply) => reply,
        Err(error) => {
            if let Some(code) = owrt_ubus::conn::error_status(&error) {
                eprintln!("dnsmasq event: {error}");
                return Ok(u8::try_from(code).unwrap_or(1));
            }
            return Err(error);
        }
    };
    let body = reply.fields_view();
    if !body.is_empty() {
        let json = owrt_ubus::convert::fields_to_json(&body)
            .map_err(|_| io::Error::other("invalid hotplug response"))?;
        let mut out = io::stdout().lock();
        out.write_all(&json.to_bytes())?;
        writeln!(out)?;
    }
    if reply.status != 0 {
        eprintln!(
            "dnsmasq event: {object}.call returned status {}",
            reply.status
        );
    }

    Ok(u8::try_from(reply.status).unwrap_or(1))
}

pub fn run(mut args: impl Iterator<Item = OsString>) -> io::Result<u8> {
    let first = args.next();
    if first.as_deref() == Some(OsStr::new(PUBLISH)) {
        return publish(args);
    }
    let args = first.into_iter().chain(args);
    if std::env::var_os("USER_DHCPSCRIPT").is_some_and(|p| Path::new(&p).is_file()) {
        // argv and environment changes made in the sourced hook reach the
        // publisher. An explicit exit prevents the publisher as before.
        return Err(Command::new("/bin/sh")
            .arg("-c")
            .arg(". \"$USER_DHCPSCRIPT\" \"$@\"; exec /usr/lib/dnsmasq/dhcp-script.sh --dnsmasq-publish \"$@\"")
            .arg(ENTRY)
            .args(args)
            .exec());
    }
    publish(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_ubus::blob::fields;

    #[test]
    fn event_names_and_order_match_the_stock_envelope() {
        const CASES: &[(&str, &str, &[&str])] = &[
            (
                "add",
                "hotplug.dhcp",
                &["MACADDR=one", "IPADDR=two", "ACTION=add", "HOSTNAME=three"],
            ),
            (
                "del",
                "hotplug.dhcp",
                &[
                    "MACADDR=one",
                    "IPADDR=two",
                    "ACTION=remove",
                    "HOSTNAME=three",
                ],
            ),
            (
                "old",
                "hotplug.dhcp",
                &[
                    "MACADDR=one",
                    "IPADDR=two",
                    "ACTION=update",
                    "HOSTNAME=three",
                ],
            ),
            (
                "arp-add",
                "hotplug.neigh",
                &["MACADDR=one", "IPADDR=two", "ACTION=add"],
            ),
            (
                "arp-del",
                "hotplug.neigh",
                &["MACADDR=one", "IPADDR=two", "ACTION=remove"],
            ),
            (
                "tftp",
                "hotplug.tftp",
                &[
                    "ACTION=add",
                    "TFTP_SIZE=one",
                    "TFTP_ADDR=two",
                    "TFTP_PATH=three",
                ],
            ),
        ];
        for (event, expected_object, expected_values) in CASES {
            let args = [*event, "one", "two", "three"].map(OsString::from);
            let env = [("DNSMASQ_A", "a value"), ("OTHER_FIXTURE", "ignored")]
                .map(|(k, v)| (k.into(), v.into()));
            let (obj, message) = packet(&args, env).unwrap();
            assert_eq!(obj, *expected_object);
            let mut rows = fields(message.payload());
            let env = rows.next().unwrap();
            assert_eq!(env.name, "env");
            assert!(rows.next().is_none());
            let mut values = env.children().map(|f| f.as_str().unwrap());
            assert_eq!(values.next(), Some("DNSMASQ_A=a value"));
            assert!(values.eq(expected_values.iter().copied()));
        }
        assert!(packet(&[OsString::from("unknown")], []).is_none());
        let (_, empty) = packet(&[OsString::from("add")], []).unwrap();
        assert_eq!(
            fields(empty.payload())
                .next()
                .unwrap()
                .children()
                .last()
                .unwrap()
                .as_str(),
            Some("HOSTNAME=")
        );
    }
}
