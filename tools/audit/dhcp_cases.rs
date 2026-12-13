//! Staged file reloads (warm page cache) and lease encoding (no disk flush).
use dnsmasq_rs::config::dhcp::{DhcpOption, HostConfig, HostFiles};
use dnsmasq_rs::config::ethers::Ethers;
use dnsmasq_rs::dhcp::files_runtime::{BankUpdate, DhcpFiles, FileDiagnostic};
use dnsmasq_rs::dhcp::lease::{ClientIdentity, LeaseStore};
use std::net::Ipv4Addr;

fn leases(count: u8, extras: bool) -> LeaseStore {
    let mut store = LeaseStore::new(count.into());
    for i in 0..count {
        // Non-monotone insertion order, so sorting by IP will fail comparison.
        let ip = Ipv4Addr::new(192, 0, 2, 1 + (u16::from(i) * 137 % u16::from(count)) as u8);
        let client = ClientIdentity {
            hardware_type: 1,
            hardware_address: vec![2, 0, 0, 0, 0, i],
            client_id: (i % 2 == 0).then(|| vec![1, i]),
        };
        store.allocate(ip, client).unwrap();
        store.set_expires(ip, 43200, 100).unwrap();
        store
            .set_hostname(ip, Some(format!("h{i}").as_bytes()), false, None, false)
            .unwrap();
        if extras && i % 2 == 0 {
            store.set_agent_id(ip, Some(&[i, 255])).unwrap();
        }
        if extras && i % 3 == 0 {
            store.set_vendor_class(ip, Some(&[0xab, i])).unwrap();
        }
    }
    store
}

fn drain(files: &mut DhcpFiles, base: &[HostConfig], verify: bool) -> BankUpdate {
    loop {
        let step = files.step(base);
        for item in step.diagnostics {
            match item {
                FileDiagnostic::Read(path) if verify => eprintln!("read {}", path.display()),
                FileDiagnostic::Read(_) => (),
                FileDiagnostic::File(e) if verify => eprintln!("{e}"),
                _ => panic!("{item}"),
            }
        }
        if let Some(update) = step.update {
            assert!(update.replacement && update.refresh_hosts && !files.busy());
            return update;
        }
        assert!(step.runnable);
    }
}

fn publish(
    files: &mut DhcpFiles,
    base: &[HostConfig],
    verify: bool,
) -> (Ethers, Vec<HostConfig>, Vec<DhcpOption>) {
    let mut ethers = Ethers::new(base);
    assert!(ethers.audit_begin(files, base));
    let update = drain(files, base, verify);
    ethers.audit_install(update.hosts, base);
    let current = ethers.hosts().to_vec();
    (ethers, current, update.options)
}

fn verify(count: u8, extras: bool, inline: bool) {
    let base = inline.then(|| HostConfig {
        address: Some(Ipv4Addr::new(192, 0, 2, 253)),
        hostname: Some(b"main".to_vec()),
        ..Default::default()
    });
    let hosts = [b"hosts".to_vec()];
    let mut files = DhcpFiles::new(&hosts, &[b"opts".to_vec()], &[]).unwrap();
    let mut sync = HostFiles::new(&hosts);
    for _ in 0..2 {
        let (_, current, options) = publish(&mut files, base.as_slice(), true);
        let report = sync.reload(base.as_slice());
        assert!(report.ready());
        assert_eq!(report.errors.len(), 2);
        assert_eq!(report.hosts, current);
        for h in report.hosts {
            println!(
                "H {} {}",
                h.address.unwrap(),
                String::from_utf8(h.hostname.unwrap()).unwrap()
            );
        }
        for o in options {
            println!(
                "O {} {}",
                o.code,
                String::from_utf8(o.value.bytes(None, false)).unwrap()
            );
        }
    }
    leases(count, extras)
        .write_leases(std::io::stdout().lock())
        .unwrap();
}

pub fn run() {
    let mut args = std::env::args().skip(1);
    if let Some(n) = args.next() {
        return verify(
            n.parse().unwrap(),
            args.next().unwrap() == "1",
            args.next().unwrap() == "1",
        );
    }
    for (count, n) in [(6, 40_000), (150, 1_500)] {
        for extras in [false, true] {
            let store = leases(count, extras);
            super::measure(&format!("leases-{count}-{extras}"), n, || {
                let mut bytes = Vec::new();
                store.write_leases(&mut bytes).unwrap();
                bytes
            });
        }
    }
    for (base_len, hosts, opts, n) in [
        (6, 0, 0, 40_000),
        (150, 0, 0, 1_500),
        (0, 6, 6, 1_000),
        (6, 6, 6, 1_000),
        (0, 150, 150, 120),
        (150, 6, 0, 600),
        (150, 0, 6, 600),
        (0, 1024, 0, 5),
        (0, 0, 1024, 5),
        (0, 1024, 1024, 4),
    ] {
        let base: Vec<_> = (0..base_len)
            .map(|i| HostConfig {
                address: Some(Ipv4Addr::new(192, 0, 2, i + 1)),
                hostname: Some(format!("main-{i}").into_bytes()),
                ..Default::default()
            })
            .collect();
        let paths = |kind: &str, n: usize| {
            if n == 0 {
                vec![]
            } else {
                vec![format!("{}/{}-{n}", env!("CARGO_MANIFEST_DIR"), kind).into_bytes()]
            }
        };
        let mut files = DhcpFiles::new(&paths("hosts", hosts), &paths("opts", opts), &[]).unwrap();
        assert!(files.begin_reload(&base));
        let check = drain(&mut files, &base, false);
        assert_eq!((check.hosts.len(), check.options.len()), (hosts, opts));
        drop(check);
        super::measure(&format!("bank-{base_len}-{hosts}-{opts}"), n, || {
            assert!(files.begin_reload(&base));
            drain(&mut files, &base, false)
        });
        super::measure(&format!("publish-{base_len}-{hosts}-{opts}"), n, || {
            publish(&mut files, &base, false)
        });
    }
}
