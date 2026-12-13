// check_records.py prepends the isolated firmware helper and country encoder.
use owrt_odhcpd::config::{Config, PoolConfig};
use owrt_odhcpd::leases::{audit, Lease, LeaseAddress, LeaseKind, StateFiles};
use owrt_odhcpd::model::Clock;
use std::collections::BTreeSet;
use std::hint::black_box;
use std::io::Write;

const CLOCK: Clock = Clock {
    monotonic_ms: 100_000,
    unix_seconds: 2_000_000_000,
};

fn lease(i: u16) -> Lease {
    Lease {
        pool: "lan".into(),
        device: "br-lan".into(),
        interface_index: 7,
        duid: i.to_be_bytes().to_vec(),
        iaid: i.into(),
        kind: LeaseKind::Na,
        assigned: i.into(),
        prefix_length: 128,
        hostname: Some(format!("client-{i}").into_bytes()),
        hostname_valid: true,
        bound: true,
        is_static: false,
        configured_host: None,
        lease_time: 5400,
        valid_until: 5500,
        preferred_until: 2800,
        peer: "[fe80::2]:546".parse().unwrap(),
        addresses: vec![LeaseAddress {
            address: std::net::Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, i + 1),
            length: 128,
            preferred_until: 2800,
            valid_until: 5500,
        }],
    }
}

fn config() -> Config {
    let mut pool = PoolConfig::new("lan");
    pool.dhcpv6 = true;
    pool.domains.push("test.".into());
    Config {
        pools: vec![pool],
        lease_file: None,
        hosts_dir: None,
        lease_trigger: None,
        ..Config::default()
    }
}

fn verify() {
    let mut stdout = std::io::stdout().lock();
    let mut emit = |bytes: &[u8]| {
        stdout
            .write_all(&u32::try_from(bytes.len()).unwrap().to_be_bytes())
            .unwrap();
        stdout.write_all(bytes).unwrap();
    };
    for cur in ["", "D", "DE-extra", "??", "é", "de"] {
        emit(country_payload(cur).payload());
    }
    assert_eq!(iw::IWINFO_ISO3166_NAMES.len(), 247);
    for item in &iw::IWINFO_ISO3166_NAMES {
        let code = item.iso3166.to_be_bytes();
        emit(country_payload(std::str::from_utf8(&code).unwrap()).payload());
    }
    for n in 0..=128 {
        for m in [1, 3, 16, 139] {
            let names: Vec<_> = (0..n)
                .map(|i| format!("port.{}", (n - i) * 17 % m))
                .collect();
            let expected: BTreeSet<_> = names.iter().cloned().collect();
            let got = sort_uniq(names);
            assert!(got.iter().eq(&expected));
        }
    }
    let mut cfg = config();
    let mut state = StateFiles::default();
    let mut rows = vec![lease(0), lease(1), lease(2)];
    for (step, expected) in [
        true, false, false, true, true, true, true, true, true, true, false, true, true, true,
        true, false, true, false,
    ]
    .into_iter()
    .enumerate()
    {
        match step {
            0 => (),
            1 => rows[0].valid_until += 17,
            2 => cfg.pools[0].domains.clear(),
            3 => rows.swap(0, 2),
            4 => rows.push(lease(0)),
            5 => rows[0].addresses[0].valid_until = CLOCK.seconds(),
            6 => rows[1].kind = LeaseKind::Pd,
            7 => rows[2].hostname = Some(vec![255]),
            8 => rows[2].hostname_valid = false,
            9 => rows[3].hostname = None,
            10 => rows[3].addresses.clear(),
            11 => rows.push(lease(4)),
            12 => rows[4].addresses.push(lease(7).addresses.pop().unwrap()),
            13 => rows[4].valid_until = CLOCK.seconds(),
            14 => rows.push(lease(5)),
            15 => rows[5].preferred_until = 0,
            16 => rows[5].bound = false,
            17 => rows.clear(),
            _ => unreachable!(),
        }
        assert_eq!(
            state.write(&cfg, &rows, CLOCK).unwrap(),
            expected,
            "step {step}"
        );
        emit(&owrt_odhcpd::leases::ubus_leases(
            &rows,
            &["guest".into(), "br-lan".into(), "guest".into()],
            CLOCK,
        ));
        let (mapping, hosts) = audit(&state);
        emit(&[mapping.len() as u8, hosts.len() as u8]);
        for (addr, name) in mapping {
            emit(&addr.octets());
            emit(name);
        }
        for (pool, text) in hosts {
            emit(pool.as_bytes());
            emit(text.as_bytes());
        }
    }
}

pub fn run() {
    if std::env::args().nth(1).as_deref() == Some("--verify") {
        return verify();
    }
    for cur in ["", "DE"] {
        super::measure(&format!("country-{}", cur.len()), 500, || {
            country_payload(black_box(cur)).into_payload()
        });
    }
    for (n, m, k) in [
        (6, 3, 80_000),
        (16, 16, 25_000),
        (128, 4, 4_000),
        (128, 8, 2_000),
        (128, 32, 1_000),
        (128, 128, 1_000),
        (1024, 1024, 10),
    ] {
        let names: Vec<_> = (0..n).map(|i| format!("port.{}", i * 17 % m)).collect();
        super::measure(&format!("offload-{n}-{m}"), k, || {
            sort_uniq(black_box(&names).clone())
        });
    }
    let cfg = config();
    for (n, k) in [(6, 20_000), (150, 800)] {
        let mut rows: Vec<_> = (0..n).map(lease).collect();
        let devices = ["guest".to_owned(), "br-lan".to_owned(), "guest".to_owned()];
        super::measure(&format!("ipv6leases-{n}"), k, || {
            owrt_odhcpd::leases::ubus_leases(black_box(&rows), &devices, CLOCK)
        });
        let mut files = StateFiles::default();
        assert!(files.write(&cfg, &rows, CLOCK).unwrap());
        for changed in [false, true] {
            super::measure(&format!("renew-{n}-{changed}"), k, || {
                let last = rows.last_mut().unwrap();
                last.valid_until ^= 1;
                if changed {
                    last.hostname.as_mut().unwrap()[0] ^= 1;
                }
                let result = files.write(&cfg, black_box(&rows), CLOCK).unwrap();
                assert_eq!(result, changed);
                result
            });
        }
    }
}
