//! Offline decoder and encoder properties. No network, root, ambient address,
//! clock, entropy or packet capture required.
use super::cli::Config;
use super::fixtures::*;
use super::hook::Hook;
use super::options::{self, NAMES};
use super::wire::{Address, Binding, Frame, Message, PREFIX, Packet, RX_MAX, Server, strip_udp};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::net::Ipv4Addr;

fn cfg(args: &[&str]) -> Result<Config, String> {
    Config::parse(
        ["-i", "eth0.7"]
            .into_iter()
            .chain(args.iter().copied())
            .map(OsString::from),
    )
}
fn fields(message: &[u8]) -> Vec<(u8, &[u8])> {
    let mut tail = &message[240..];
    let mut out = Vec::new();
    while tail[0] != 255 {
        let n = tail[1] as usize;
        out.push((tail[0], &tail[2..2 + n]));
        tail = &tail[2 + n..];
    }
    assert!(tail[1..].iter().all(|b| *b == 0));
    out
}

#[test]
fn cli_surface_and_wire_identity() {
    let mut config = cfg(&[
        "-vBf",
        "-O121",
        "--request-option=0x77",
        "--request-option",
        "dns",
        "-O121",
        "-x",
        "hostname:edge",
        "-x",
        "hostname:second",
        "-x",
        "dns:192.0.2.1,192.0.2.2",
        "-x",
        "dns:192.0.2.3",
        "-F",
        "edge.example",
        "-x",
        "0x51:ff",
        "-r",
        "192.0.2.100",
    ])
    .unwrap();
    config.set_mac(LINK.mac);
    let frame = Frame::new(
        Message::Discover(config.requested),
        ID,
        u16::MAX,
        LINK.mac,
        &config,
    );
    let dhcp = &frame.bytes()[PREFIX..];
    assert_eq!(&dhcp[8..12], &[255, 255, 128, 0]);
    let opts = fields(dhcp);
    let bytes = |key| opts.iter().find(|v| v.0 == key).unwrap().1;
    assert_eq!(bytes(50), &WAN);
    assert_eq!(bytes(57), &[2, 64]);
    assert_eq!(bytes(55), &[1, 3, 6, 12, 15, 28, 42, 119, 121]);
    assert_eq!(bytes(61), &[1, 2, 0, 0, 0, 0, 7]);
    assert_eq!(bytes(60), b"udhcp 1.37.0");
    assert_eq!(bytes(12), b"edge");
    assert_eq!(bytes(81), b"\x01\0\0edge.example");
    assert_eq!(bytes(6), &[192, 0, 2, 1, 192, 0, 2, 2, 192, 0, 2, 3]);
    let mut config = cfg(&[
        "-C",
        "-V",
        "",
        "-o",
        "-x",
        "0x3d:aa:bb:cc",
        "-x",
        "222:'hi there'",
    ])
    .unwrap();
    config.set_mac([0; 6]);
    let binding = Binding {
        ip: Address::new(Ipv4Addr::from(WAN)).unwrap(),
        server: Server(Ipv4Addr::from(SERVER)),
    };
    let frame = Frame::new(Message::Release(binding), ID, 0, LINK.mac, &config);
    assert_eq!(frame.bytes().len(), 300);
    assert_eq!(
        fields(frame.bytes()),
        vec![
            (53, &[7][..]),
            (54, &SERVER[..]),
            (61, &[0xaa, 0xbb, 0xcc][..])
        ]
    );
    let frame = Frame::new(Message::Renew(binding), ID, 2, LINK.mac, &config);
    assert_eq!(
        fields(frame.bytes()),
        vec![
            (53, &[3][..]),
            (57, &[2, 64][..]),
            (61, &[0xaa, 0xbb, 0xcc][..]),
            (222, &b"hi there"[..])
        ]
    );
}

#[test]
fn numeric_option_codes_are_scalars_even_for_named_lists() {
    for spec in NAMES {
        let first = format!("-x{}:01", spec.code);
        let second = format!("-x{}:02", spec.code);
        let client = cfg(&["-V", "", "-C", &first, &second]).unwrap();
        assert_eq!(client.fields, [(spec.code, vec![1])]);
    }
    let client = cfg(&["-C", "-V", "", "-x6:c0000201", "-xdns:192.0.2.2"]).unwrap();
    assert_eq!(client.fields, [(6, vec![192, 0, 2, 1, 192, 0, 2, 2])]);
}

#[test]
fn every_name_and_numeric_parameter_is_cumulative_and_order_independent() {
    let mut args = vec![
        "-ieth0.7".to_owned(),
        "-oC".to_owned(),
        "-V".to_owned(),
        String::new(),
    ];
    for item in NAMES.iter().rev() {
        assert_eq!(
            options::by_name(item.name.as_bytes()).unwrap().code,
            item.code
        );
        assert_eq!(options::by_code(item.code).unwrap().name, item.name);
        args.push(format!("-O{}", item.name));
    }
    let names = Config::parse(args.iter().map(OsString::from)).unwrap();
    assert_eq!(
        names.parameters,
        NAMES.iter().map(|n| n.code).collect::<Vec<_>>()
    );
    args.extend((0..=254).map(|i| format!("-O{i}")));
    let all = Config::parse(args.iter().map(OsString::from)).unwrap();
    assert_eq!(all.parameters, (1..=254).collect::<Vec<_>>());
    assert_eq!(
        Frame::new(Message::Discover(None), ID, 0, LINK.mac, &all)
            .bytes()
            .len(),
        PREFIX + 240 + 3 + 4 + 256 + 1
    );
}

#[test]
fn invalid_local_settings_fail_before_an_interface_or_hook_is_opened() {
    for args in [
        &["--not-an-option"][..],
        &["--request-option=255"],
        &["--client-port", "68"],
        &["-x", "61:xyz"],
        &["-t", "-1"],
        &["-T", "2147483648"],
        &["-r", "1.2.3.400"],
        &["-O", "unknown"],
        &["-i", "0123456789abcdef"],
        &["-x", "0:12"],
        &["-a"],
        &["--foreground=yes"],
        &["--re"],
        &["-O"],
    ] {
        assert!(cfg(args).is_err(), "{args:?}");
    }
    assert!(Config::parse(Vec::<OsString>::new()).is_err());
    let size = |n| cfg(&["-V", &"x".repeat(n), "-F", &"y".repeat(252)]);
    assert!(size(100).is_err());
    assert_eq!(
        options::address(b"0xc0.0.2.0144"),
        Some(Ipv4Addr::from(WAN))
    );
}

#[test]
fn strict_prefixes_cannot_trigger_a_callback_and_padding_does_not_change_fields() {
    let packet = rich_ack();
    for prefix in 0..packet.len() {
        assert!(Packet::decode(&packet[..prefix], ID, LINK.mac).is_none());
    }
    for (pos, x) in [(0, 1), (1, 3), (2, 5), (5, 0), (31, 17), (236, 1)] {
        let mut other = packet.clone();
        other[pos] = x;
        assert!(Packet::decode(&other, ID, LINK.mac).is_none());
    }
    for n in packet.len()..=RX_MAX - PREFIX {
        let mut body = packet.clone();
        body.resize(n, 0);
        let parsed = Packet::decode(&body, ID, LINK.mac).unwrap();
        let mut count = 0;
        Hook::Bound(&parsed).visit("eth0.7", |_, _| count += 1);
        assert_eq!(count, include_str!("wan.env").lines().count());
    }
    let mut too_long = packet;
    too_long.resize(RX_MAX - PREFIX + 1, 0);
    assert!(Packet::decode(&too_long, ID, LINK.mac).is_none());
    for invalid in [
        reply(5, WAN, Some(SERVER), Some(0)),
        reply(5, [0; 4], Some(SERVER), Some(60)),
        reply(2, [255; 4], Some(SERVER), None),
        reply(2, WAN, Some([224, 0, 0, 1]), None),
    ] {
        assert!(Packet::decode(&invalid, ID, LINK.mac).is_none());
    }
}

fn check(bytes: &[u8]) -> u16 {
    let mut sum = 0u64;
    for (i, &byte) in bytes.iter().enumerate() {
        sum += u64::from(byte) << if i % 2 == 0 { 8 } else { 0 };
    }
    while sum > 65535 {
        sum = (sum & 65535) + (sum >> 16);
    }
    !(sum as u16)
}

fn ipv4(body: &[u8]) -> Vec<u8> {
    let mut data = vec![0; PREFIX];
    data.extend_from_slice(body);
    data[0] = 0x45;
    data[2..4].copy_from_slice(&((body.len() + 28) as u16).to_be_bytes());
    data[8] = 42;
    data[9] = 17;
    data[12..16].copy_from_slice(&SERVER);
    data[16..20].fill(255);
    data[20..24].copy_from_slice(&[0, 67, 0, 68]);
    data[24..26].copy_from_slice(&((body.len() + 8) as u16).to_be_bytes());
    let mut udp = data[12..20].to_vec();
    udp.extend([0, 17, data[24], data[25]]);
    udp.extend_from_slice(&data[20..]);
    data[26..28].copy_from_slice(&check(&udp).to_be_bytes());
    let sum = check(&data[..20]);
    data[10..12].copy_from_slice(&sum.to_be_bytes());
    data
}

#[test]
fn independent_ipv4_checksum_and_udp_pending_contract() {
    let mut body = rich_ack();
    for _ in 0..2 {
        let mut ip = ipv4(&body);
        for n in 0..ip.len() {
            assert!(strip_udp(&ip[..n], false).is_none());
        }
        assert_eq!(strip_udp(&ip, false), Some(body.as_slice()));
        ip.extend([0; 6]);
        assert_eq!(strip_udp(&ip, false), Some(body.as_slice()));
        ip[26] ^= 1;
        assert!(strip_udp(&ip, false).is_none());
        assert_eq!(strip_udp(&ip, true), Some(body.as_slice()));
        ip[26..28].fill(0);
        assert_eq!(strip_udp(&ip, false), Some(body.as_slice()));
        for index in [0, 2, 9, 10, 23, 24] {
            let mut other = ip.clone();
            other[index] ^= 1;
            assert!(strip_udp(&other, true).is_none());
        }
        body.push(0);
    }
}

#[test]
fn bounded_tlv_property_walk_preserves_order_and_binary_content() {
    // Data generation and expected output deliberately share no decoder.
    let mut seed = 0x51ee_ded5u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    for _ in 0..4096 {
        let mut body = reply(5, WAN, Some(SERVER), Some(60));
        body.pop();
        let mut expected = BTreeMap::new();
        for _ in 0..1 + random() % 16 {
            let code = 160 + (random() % 12) as u8;
            let data = (0..1 + random() % 14)
                .map(|_| (random() >> 24) as u8)
                .collect::<Vec<_>>();
            if random() % 2 == 0 {
                body.push(0);
            }
            tlv(&mut body, code, &data);
            let value = expected
                .entry(format!("opt{code}"))
                .or_insert_with(String::new);
            for b in data {
                value.push_str(&format!("{b:02x}"));
            }
        }
        body.push(255);
        let packet = Packet::decode(&body, ID, LINK.mac).unwrap();
        assert_eq!(packet.fields().count(), expected.len() + 3);
        Hook::Renew(&packet).visit("eth0.7", |k, v| {
            if k.starts_with("opt1") {
                assert_eq!(expected.remove(k).unwrap().as_bytes(), v);
            }
        });
        assert!(expected.is_empty());
    }
}

#[test]
fn maximum_option_density_preserves_first_occurrence_order() {
    // All three ranges can independently terminate, with 1 spare octet
    // in the file area. Include a second and third part for the last code.
    let mut body = reply(5, WAN, Some(SERVER), Some(60));
    body.pop();
    tlv(&mut body, 52, &[3]);
    let first_tlv = body.len();
    let codes = (1..=254)
        .filter(|code| !matches!(code, 51..=54))
        .collect::<Vec<_>>();
    let mut order = vec![53, 54, 51];
    let mut next = 0;
    for (start, end) in [(0, RX_MAX - PREFIX), (108, 236), (44, 108)] {
        let mut out = if start == 0 {
            std::mem::take(&mut body)
        } else {
            Vec::new()
        };
        let available = end - start;
        while out.len() + 3 < available {
            let code = codes[next];
            next += 1;
            tlv(&mut out, code, &[code]);
            order.push(code);
        }
        out.push(255);
        out.resize(available, 0);
        if start == 0 {
            body = out;
        } else {
            body[start..end].copy_from_slice(&out);
        }
    }
    let packet = Packet::decode(&body, ID, LINK.mac).unwrap();
    assert_eq!(
        packet.fields().map(|(code, _)| code).collect::<Vec<_>>(),
        order
    );
    assert!(order.len() > 185);
    for range in [108..236, 44..108] {
        let mut parts = Vec::new();
        tlv(&mut parts, 224, &[range.start as u8]);
        parts.push(255);
        body[range.start..range.start + parts.len()].copy_from_slice(&parts);
    }
    body[first_tlv..first_tlv + 3].copy_from_slice(&[224, 1, 0]);
    let packet = Packet::decode(&body, ID, LINK.mac).unwrap();
    assert_eq!(
        packet.fields().find(|&(key, _)| key == 224).unwrap().1,
        [0, 108, 44]
    );
}

#[test]
fn every_route_width_and_option_overload_use_the_combined_message() {
    for width in 0u8..=32 {
        let mut body = reply(5, WAN, Some(SERVER), Some(60));
        body.pop();
        tlv(&mut body, 52, &[3]);
        let dest = [198, 51, 100, 128];
        let len = usize::from(width.div_ceil(8));
        let mut route = vec![width];
        route.extend_from_slice(&dest[..len]);
        route.extend(SERVER);
        tlv(&mut body, 121, &route);
        tlv(&mut body, 119, b"\x03lab\x04test\0");
        body.push(255);
        body[108..116].copy_from_slice(b"\x77\x05\x02ex\xc0\x04\xff");
        body[44..50].copy_from_slice(b"\x38\x03yes\xff");
        let packet = Packet::decode(&body, ID, LINK.mac).unwrap();
        let mut values = BTreeMap::new();
        Hook::Renew(&packet).visit("eth0.7", |k, v| {
            values.insert(k.to_owned(), String::from_utf8(v.to_owned()).unwrap());
        });
        assert!(!values.contains_key("boot_file") && !values.contains_key("sname"));
        assert_eq!(values["search"], "lab.test ex.test");
        assert_eq!(values["message"], "yes");
        let mut masked = dest;
        masked[len..].fill(0);
        assert_eq!(
            values["staticroutes"],
            format!("{}/{width} 192.0.2.1", Ipv4Addr::from(masked))
        );
    }
}
