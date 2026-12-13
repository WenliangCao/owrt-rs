// check_records.py prepends the isolated formatting and reply projections.
#[path = "../../rpcd/src/reply.rs"]
#[allow(
    dead_code,
    reason = "only one successful DATA frame is emitted in this example"
)]
mod reply;
struct Entry {
    ssid: [u8; 33],
}

fn ssids() -> Vec<Entry> {
    (0..=33)
        .map(|n| {
            let mut ssid = [255; 33];
            if n < ssid.len() {
                ssid[n] = 0;
            }
            Entry { ssid }
        })
        .collect()
}

fn wire(reply: &Reply) -> &[u8] {
    assert_eq!((reply.code, reply.data.len()), (status::OK, 1));
    let bytes = reply.data.single().unwrap();
    assert_eq!(&reply.data[0], bytes);
    assert!(reply.data.iter().eq([bytes]));
    bytes
}
use owrt_odhcpd::config::{Config, PoolConfig};
use owrt_odhcpd::leases::{audit, Lease, LeaseAddress, LeaseKind, StateFiles};
use owrt_odhcpd::model::Clock;
use std::collections::BTreeSet;
use std::fs;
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
        emit(wire(&finish(country_payload(cur))));
    }
    assert_eq!(iw::IWINFO_ISO3166_NAMES.len(), 247);
    for item in &iw::IWINFO_ISO3166_NAMES {
        let code = item.iso3166.to_be_bytes();
        let cur = std::str::from_utf8(&code).unwrap();
        emit(wire(&finish(country_payload(cur))));
    }
    let entries = ssids();
    for n in 0..=entries.len() {
        emit(wire(&ssid_reply(&entries[..n])));
    }
    for code in (0..=127).chain([0xe9, 0x4e2d, 0x1f600]) {
        let c = char::from_u32(code).unwrap();
        let want = match c {
            '<' | '>' | '&' | '"' | '\'' => format!("&#x{code:02x};"),
            _ => c.to_string(),
        };
        let sample = format!("日{c}🙂");
        let text = html_escape(&sample);
        assert_eq!(text, format!("日{want}🙂"));
        emit(text.as_bytes());
    }
    for n in 0..=128 {
        for m in [1, 3, 16, 31, 32, 33, 139] {
            let names: Vec<_> = (0..n)
                .map(|i| format!("port.{}", (n - i) * 17 % m))
                .collect();
            let expected: BTreeSet<_> = names.iter().cloned().collect();
            let got = sort_uniq(names);
            assert!(got.iter().eq(&expected));
        }
    }
    let root = std::path::PathBuf::from(std::env::args_os().nth(2).unwrap());
    let mut cfg = config();
    let path = root.join("leases");
    let hosts = root.join("hosts");
    let lan = hosts.join("odhcpd.hosts.lan");
    cfg.lease_file = Some(path.clone());
    cfg.hosts_dir = Some(hosts.clone());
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
        emit(&fs::read(&path).unwrap());
        emit(&fs::read(&lan).unwrap());
        let mapping = audit(&state);
        emit(&[u8::try_from(mapping.len()).unwrap()]);
        for (addr, name) in mapping {
            emit(&addr.octets());
            emit(name);
        }
    }

    // Same-name pools use the first enabled domain; a failed write must
    // neither claim publication nor consume the next stale-file cleanup.
    let mut other = cfg.pools[0].clone();
    other.name = "guest".to_owned();
    other.domains = vec!["one.test.".into()];
    cfg.pools = vec![other.clone(), other];
    cfg.pools[1].domains = vec!["two.test.".into()];
    let mut row = lease(9);
    row.pool = "guest".to_owned();
    rows.push(row);
    let guest = hosts.join("odhcpd.hosts.guest");
    let tmp = hosts.join(".odhcpd.tmp");
    fs::create_dir(&tmp).unwrap();
    assert!(state.write(&cfg, &rows, CLOCK).is_err());
    assert!(lan.is_file() && !guest.exists() && audit(&state).is_empty());
    emit(&fs::read(&path).unwrap());
    fs::remove_dir(&tmp).unwrap();
    assert!(state.write(&cfg, &rows, CLOCK).unwrap());
    assert!(!lan.exists());
    let text = fs::read_to_string(&guest).unwrap();
    assert_eq!(text, "2001:db8::a\tclient-9.one.test\tclient-9\n");
    emit(text.as_bytes());

    // Publication without a directory still defines which keys become
    // stale when the directory is re-enabled on a later mapping change.
    cfg.hosts_dir = None;
    cfg.pools[0].name = "office".into();
    cfg.pools.pop();
    assert!(state.write(&cfg, &[], CLOCK).unwrap());
    let stale = hosts.join("odhcpd.hosts.office");
    fs::write(&stale, b"previous").unwrap();
    cfg.pools.clear();
    cfg.hosts_dir = Some(hosts);
    assert!(state.write(&cfg, &rows, CLOCK).unwrap());
    assert!(guest.is_file() && !stale.exists());
    emit(&fs::read(&guest).unwrap());
}

pub fn run() {
    if std::env::args().nth(1).as_deref() == Some("--verify") {
        return verify();
    }
    let entries = ssids();
    super::measure("raw-ssids", 10_000, || ssid_reply(black_box(&entries)));
    for (kind, body) in [
        ("plain", "/index.html"),
        ("quoted", "<a href='x'>&\"</a>"),
        ("utf8", "a日é>🙂"),
    ] {
        let sample = body.repeat(32);
        super::measure(&format!("escape-{kind}"), 4000, || {
            html_escape(black_box(&sample))
        });
    }
    for cur in ["", "DE"] {
        super::measure(&format!("country-{}", cur.len()), 500, || {
            finish(country_payload(black_box(cur)))
        });
    }
    for (n, m, k) in [
        (6, 3, 80_000),
        (16, 16, 25_000),
        (128, 4, 4_000),
        (128, 8, 2_000),
        (128, 16, 1_500),
        (128, 32, 1_000),
        (128, 128, 1_000),
        (1024, 8, 200),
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
        super::measure(&format!("publish-{n}"), k, || {
            let mut state = StateFiles::default();
            assert!(state.write(&cfg, black_box(&rows), CLOCK).unwrap());
            state
        });
        let mut enabled = cfg.clone();
        enabled.hosts_dir = Some("not-opened".into());
        super::measure(&format!("render-{n}"), k, || {
            owrt_odhcpd::leases::render(black_box(&rows), &enabled, CLOCK)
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
