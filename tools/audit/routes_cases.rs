//! No daemon, interfaces, transport or commands. All lifetime fields are absent.
use owrt_netifd::interface::{
    route_order, Address, Interface, Neighbor, Prefix, PrefixAssignment, Route, State,
};
use owrt_ubus::BlobBuf;
use std::cmp::Reverse;
use std::hint::black_box;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

fn routes(n: u8) -> Vec<Route> {
    (0..n)
        .map(|i| {
            let id = (u16::from(i) * 43 % u16::from(n)) as u8;
            let target = Ipv4Addr::new(192, 0, 2, id);
            Route::new(target.into(), 32, Ipv4Addr::new(192, 0, 2, 254).into())
        })
        .collect()
}

fn fixture(n: u8) -> Interface {
    let mut view = Interface::new("test");
    view.state = State::Up;
    view.proto = Some("static".to_owned());
    view.device = Some("synthetic".to_owned());
    view.l3_device = view.device.clone();
    view.config_ip.routes = routes(n);
    view.proto_ip.routes.push(Route::new(
        Ipv4Addr::UNSPECIFIED.into(),
        0,
        Ipv4Addr::new(192, 0, 2, 254).into(),
    ));
    for i in 0..n {
        let ip = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, u16::from(i) + 1);
        let mut r = Route::new(ip.into(), 128, Ipv6Addr::LOCALHOST.into());
        r.source = Ipv6Addr::from(u128::MAX).into();
        r.sourcemask = 128;
        r.flags = 0xff;
        view.proto_ip.routes.push(r);
        view.proto_ip.dns_servers.push(ip.into());
        view.proto_ip.addresses.push(Address::new(ip.into(), 64));
        view.config_ip.neighbors.push(Neighbor {
            addr: ip.into(),
            mac: None,
            proxy: 0,
            router: 1,
            enabled: true,
        });
    }
    let addr = Ipv6Addr::from(u128::MAX);
    view.config_ip
        .dns_servers
        .push("::ffff:192.0.2.1".parse().unwrap());
    view.proto_ip.prefixes.push(Prefix {
        addr,
        length: 56,
        preferred_until: None,
        valid_until: None,
        class: "test".to_owned(),
        assigned: vec![("child".into(), addr, 64)],
    });
    view.prefix_assignments.push(PrefixAssignment {
        addr,
        length: 64,
        preferred_until: None,
        valid_until: None,
        local: Some((addr, 64)),
        route: None,
        owner: None,
    });
    view
}

fn status(i: &Interface) -> BlobBuf {
    let mut blob = BlobBuf::with_capacity(1024);
    i.dump_status_with(&mut blob, 77, &i.proto_ip.prefixes);
    blob
}

fn bytes(ip: IpAddr) -> Vec<u8> {
    match ip {
        IpAddr::V4(a) => a.octets().to_vec(),
        IpAddr::V6(a) => a.octets().to_vec(),
    }
}

fn verify() {
    let mut stdout = std::io::stdout().lock();
    let mut cases = Vec::new();
    // The first two are a byte prefix pair, the last is ordered after
    // several IPv6 keys. Ordinary IpAddr::Ord cannot stand in for octets.
    let keys = [
        "32.1.13.184",
        "2001:db8::",
        "::",
        "::1",
        "::ffff:192.0.2.1",
        "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
        "0.0.0.0",
        "255.255.255.255",
    ]
    .map(|x| x.parse::<IpAddr>().unwrap());
    for ip in keys {
        for src in keys {
            let mut row = Route::new(ip, 24, ip);
            row.source = src;
            cases.push(row);
        }
    }
    for bits in 0..32u32 {
        let mut row = cases[bits as usize].clone();
        row.mask = 24 + ((bits & 1) as u8);
        row.metric = (bits >> 1) & 1;
        row.flags = (bits >> 2) & 1;
        row.sourcemask = ((bits >> 3) & 1) as u8;
        row.table = bits >> 4;
        cases.push(row);
    }
    let keys: Vec<_> = cases
        .iter()
        .map(|r| {
            (
                Reverse(r.mask),
                r.metric,
                Reverse(r.flags),
                r.sourcemask,
                r.table,
                bytes(r.source),
                bytes(r.target),
            )
        })
        .collect();
    for (a, left) in cases.iter().enumerate() {
        for (b, right) in cases.iter().enumerate() {
            let order = route_order(left, right);
            assert_eq!(order, keys[a].cmp(&keys[b]));
            stdout.write_all(&[(order as i8) as u8]).unwrap();
        }
    }
    for n in [0, 1, 4, 32] {
        let mut i = fixture(n);
        for state in [State::Down, State::Setup, State::Up, State::Teardown] {
            i.state = state;
            for bits in 0..16 {
                i.proto_ip.no_dns = bits & 1 != 0;
                i.proto_ip.no_defaultroute = bits & 2 != 0;
                i.proto_ip.no_delegation = bits & 4 != 0;
                i.updated = bits;
                for r in &mut i.proto_ip.routes {
                    r.enabled = bits & 8 != 0;
                }
                let blob = status(&i);
                let body = blob.payload();
                stdout
                    .write_all(&u32::try_from(body.len()).unwrap().to_be_bytes())
                    .unwrap();
                stdout.write_all(body).unwrap();
            }
        }
    }
}

pub fn run() {
    if std::env::args().nth(1).as_deref() == Some("--verify") {
        return verify();
    }
    for (n, reps) in [(4, 20_000), (32, 4_000), (128, 750)] {
        let rows = routes(n);
        super::measure(&format!("sort-{n}"), reps, || {
            let mut rows = black_box(&rows).clone();
            rows.sort_by(route_order);
            rows
        });
    }
    for (n, reps) in [(1, 10_000), (4, 5_000), (32, 800)] {
        let i = fixture(n);
        super::measure(&format!("status-{n}"), reps, || status(black_box(&i)));
    }
}
