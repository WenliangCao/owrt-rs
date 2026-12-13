//! Synthetic, in-memory cache costs. No DNS I/O, clock advancement or daemon.
//! Capacity 150 is the default in config/scalar.rs. Reverse shares include
//! a no-reverse control and intentionally reverse-heavy sensitivity probes.
use dnsmasq_rs::dns::{
    cache::{Cache, Kind, Policy, Record},
    wire::Name,
};
use rustix::time::{clock_getres, clock_gettime, ClockId, Timespec};
use std::hint::black_box;
use std::net::IpAddr;

const CAPACITY: usize = 150;
const NOW: i64 = 100;

fn ns(t: Timespec) -> u128 {
    std::time::Duration::try_from(t).unwrap().as_nanos()
}

fn measure(name: &str, rounds: u32, mut run: impl FnMut()) {
    for _ in 0..rounds / 10 {
        run();
    }
    let clock = ClockId::ProcessCPUTime;
    let resolution = ns(clock_getres(clock));
    let start = ns(clock_gettime(clock));
    for _ in 0..rounds {
        run();
    }
    let elapsed = ns(clock_gettime(clock)) - start;
    assert!(resolution > 0 && elapsed > 1000 * resolution);
    println!(
        "{name} {rounds} {elapsed} {:.2}",
        elapsed as f64 / rounds as f64
    );
}

fn record(i: usize, reverse: bool) -> Record {
    Record {
        name: Name::from_ascii(&format!("host{i}.test")).unwrap(),
        kind: if reverse {
            Kind::ReverseIpv4
        } else {
            Kind::Ipv4
        },
        negative: false,
        data: vec![192, 0, 2, i.try_into().unwrap()],
    }
}

fn insert(cache: &mut Cache, record: Record) {
    cache.start_insert();
    cache.insert(record, NOW, 3600).unwrap();
    assert!(cache.commit());
}

fn main() {
    // Probe absent addresses on candidate scans so the first-hit position
    // cannot vary with the process-specific name hashes. lookup_reverse scans
    // every reverse row even on a hit, so include that case separately.
    let hit: IpAddr = "192.0.2.1".parse().unwrap();
    let v4: IpAddr = "192.0.2.254".parse().unwrap();
    let v6: IpAddr = "2001:db8::1".parse().unwrap();
    for reverse in [0, 1, 32, 128] {
        let mut cache = Cache::new(CAPACITY, Policy::default());
        for i in 1..=reverse {
            insert(&mut cache, record(i, true));
        }
        let forward = record(0, false);
        insert(&mut cache, forward.clone());
        assert_eq!(cache.has_reverse_candidate(hit, NOW), reverse > 0);
        assert!(!cache.has_reverse_candidate(v4, NOW));
        assert!(!cache.has_reverse_candidate(v6, NOW));
        assert_eq!(
            cache.lookup_reverse(hit, NOW).len(),
            usize::from(reverse > 0)
        );
        if reverse != 0 {
            measure(&format!("lookup-hit-{reverse}"), 50_000, || {
                black_box(cache.lookup_reverse(black_box(hit), NOW));
            });
        }
        for (family, ip) in [("v4", v4), ("v6", v6)] {
            measure(&format!("candidate-{family}-{reverse}"), 25_000, || {
                black_box(cache.has_reverse_candidate(black_box(ip), NOW));
            });
            measure(&format!("lookup-{family}-{reverse}"), 50_000, || {
                black_box(cache.lookup_reverse(black_box(ip), NOW));
            });
        }
        measure(&format!("replace-{reverse}"), 25_000, || {
            insert(&mut cache, black_box(&forward).clone());
        });
    }
    for count in [1, 2, 4, 8, 32, 128] {
        for mixed in [false, true] {
            let name = Name::from_ascii("rrset.test").unwrap();
            let mut cache = Cache::new(CAPACITY, Policy::default());
            cache.start_insert();
            let mut expected = 0;
            for i in 1..=count {
                let mut row = record(i, false);
                row.name = name.clone();
                if mixed && i % 2 == 0 {
                    row.kind = Kind::Ipv6;
                    row.data = vec![i as u8; 16];
                } else {
                    expected += 1;
                }
                cache.insert(row, NOW, 3600).unwrap();
            }
            assert!(cache.commit());
            let mut lookup = || cache.lookup(black_box(&name), &[Kind::Ipv4], NOW, true);
            assert_eq!(lookup().len(), expected);
            let mode = if mixed { "mixed" } else { "all" };
            measure(&format!("rotate-{mode}-{count}"), 8_000, || {
                black_box(lookup());
            });
        }
    }
    let records: Vec<_> = (0..=CAPACITY).map(|i| record(i, false)).collect();
    let mut cache = Cache::new(CAPACITY, Policy::default());
    for r in &records[..CAPACITY] {
        insert(&mut cache, r.clone());
    }
    measure("snapshot", 4_000, || {
        black_box(cache.snapshot());
    });
    measure("snapshot-clear", 4_000, || {
        let mut view = cache.snapshot();
        view.clear();
        black_box(view);
    });
    let mut next = CAPACITY;
    measure("spill-forward", 30_000, || {
        insert(&mut cache, black_box(&records[next]).clone());
        next = (next + 1) % records.len();
    });
    assert!(cache
        .lookup(&records[next].name, &[Kind::Ipv4], NOW, false)
        .is_empty());
}
