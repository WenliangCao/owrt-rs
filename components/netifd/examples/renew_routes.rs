//! Offline projection of the two notification paths (no netlink, ubus or clocks in the model).
#![deny(clippy::undocumented_unsafe_blocks)]

use owrt_netifd::{interface, sys};
#[path = "../../rpcd/examples/profile_support/mod.rs"]
mod profile_support;
#[path = "../src/proto_routes.rs"]
mod proto_routes;

use interface::{route_order, Route};
use std::hint::black_box;
use std::net::{IpAddr, Ipv6Addr};
use std::time::Instant;

#[derive(Debug, PartialEq)]
struct Output {
    published: Vec<Route>,
    changed: bool,
    deletes: usize,
    writes: usize,
}

// Gate only on an already successful, unexpired lease. Kernel operations are
// counted, not timed. These workloads assume writes succeed; failure injection
// and order comparisons belong in the binary's independent differential tests.
fn reconcile<const PREVIOUS: bool>(old: &[Route], arrivals: &[Route], keep: bool) -> Output {
    let copy = PREVIOUS.then(|| old.to_vec());
    let old = copy.as_deref().unwrap_or(old);
    let mut published = if keep { old.to_vec() } else { Vec::new() };
    let mut seen: Vec<Route> = Vec::new();
    let mut indexed = proto_routes::Renewal::new(if PREVIOUS { &[] } else { old });
    let mut writes = 0;
    for r in arrivals {
        let found = if PREVIOUS {
            if seen.iter().any(|a| route_order(a, r).is_eq()) {
                None
            } else {
                old.iter().find(|a| route_order(a, r).is_eq())
            }
        } else {
            indexed.claim(r)
        };
        if !found.is_some_and(|p| proto_routes::keep_proto_route(p, r, 100)) {
            writes += 1;
        }
        if PREVIOUS {
            published.retain(|a| !route_order(a, r).is_eq());
            published.push(r.clone());
            seen.push(r.clone());
        } else {
            proto_routes::record(&mut published, r.clone());
        }
    }
    let (deletes, changed) = if PREVIOUS {
        let deletes = old
            .iter()
            .filter(|a| {
                a.enabled
                    && !published
                        .iter()
                        .any(|b| proto_routes::same_kernel_route(a, b))
            })
            .count();
        let same = |a: &Route, b: &Route| {
            a.target == b.target
                && a.mask == b.mask
                && a.table == b.table
                && a.metric == b.metric
                && a.source == b.source
                && a.sourcemask == b.sourcemask
        };
        let changed = old.len() != published.len()
            || !old.iter().all(|a| published.iter().any(|b| same(a, b)))
            || !published.iter().all(|a| old.iter().any(|b| same(a, b)));
        published.sort_by(route_order);
        (deletes, changed)
    } else {
        (
            proto_routes::withdrawals(old, &published).count(),
            proto_routes::changed(old, &published),
        )
    };
    Output {
        published,
        changed,
        deletes,
        writes,
    }
}

fn workload(shape: &str, n: usize) -> (Vec<Route>, Vec<Route>, bool) {
    let mut old = (0..n)
        .map(|i| {
            let target = Ipv6Addr::new(0x2001, 0xdb8, (i / 4) as u16, 0, 0, 0, 0, 0);
            let mut r = Route::new(target.into(), 48, Ipv6Addr::LOCALHOST.into());
            r.source = IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, (i % 4) as u16, 1, 0, 0, 0, 0));
            r.sourcemask = 64;
            r.valid_until = Some(120);
            r
        })
        .collect::<Vec<_>>();
    let mut incoming = old.clone();
    old.sort_by(route_order);
    for r in &mut incoming {
        r.valid_until = Some(150);
    }
    match shape {
        "source" => (),
        "reverse" => incoming.sort_by(|a, b| route_order(b, a)),
        "keep" => incoming.sort_by(route_order),
        "first" => old.clear(),
        "withdraw" => incoming.clear(),
        "sparse" => incoming = vec![old.last().unwrap().clone()],
        "drift" => {
            for r in &mut incoming {
                r.metric = 3;
            }
        }
        "repeated" => {
            old.truncate(1);
            incoming.fill(old[0].clone());
        }
        _ => unreachable!(),
    }
    (old, incoming, shape == "keep")
}

// Input envelope shared by the independent pinned-C projection. A zero
// lifetime is not used: a still-live deadline change should not force a write.
fn oracle_routes() {
    fn sample(id: u8) -> Route {
        let mut r = Route::new(
            Ipv6Addr::UNSPECIFIED.into(),
            0,
            Ipv6Addr::UNSPECIFIED.into(),
        );
        r.valid_until = Some(120);
        match id {
            0 => (),
            1 => r.mask = 64,
            2 => r.metric = 3,
            3 => r.source = Ipv6Addr::LOCALHOST.into(),
            4 => r.sourcemask = 64,
            5 => r.target = Ipv6Addr::LOCALHOST.into(),
            6 => r.table = 12,
            7 => r.nexthop = Ipv6Addr::LOCALHOST.into(),
            8 => r.mtu = 1280,
            9 => r.ty = 1,
            10 => r.proto = 8,
            11 => r.failed = true,
            12 => r.valid_until = Some(180),
            13 => r.flags = interface::devroute::MTU,
            14 => r.flags = interface::devroute::METRIC,
            15 => r.flags = interface::devroute::TABLE,
            _ => unreachable!(),
        }
        r
    }
    for i in 0..16 {
        for j in 0..16 {
            let (a, b) = (sample(i), sample(j));
            let ord = route_order(&a, &b) as i8;
            let keep = u8::from(proto_routes::keep_proto_route(&a, &b, 100));
            println!("{i},{j},{ord},{keep}");
        }
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--oracle") {
        oracle_routes();
        return;
    }
    let check_only = std::env::args().skip(1).any(|s| s == "--check");
    let alloc = std::env::args().nth(1).as_deref() == Some("--alloc");
    if alloc {
        println!("stage,iterations,ns_per_op,allocations,reallocations,allocated_bytes");
    } else {
        println!("shape,n,round,phase,order,count,v1,v2,v3,v4");
    }
    for (shape, n) in [0, 1, 2, 4, 8, 16, 32, 128, 512]
        .map(|n| ("source", n))
        .into_iter()
        .chain(
            [
                "reverse", "keep", "first", "withdraw", "sparse", "drift", "repeated",
            ]
            .into_iter()
            .map(|s| (s, 128)),
        )
    {
        let (old, arrivals, keep) = workload(shape, n);
        let op = |before: bool| {
            let input = black_box((&old, &arrivals, keep));
            if before {
                reconcile::<true>(input.0, input.1, input.2)
            } else {
                reconcile::<false>(input.0, input.1, input.2)
            }
        };
        assert_eq!(op(true), op(false));
        if check_only {
            continue;
        }
        if alloc {
            for (tag, before) in [("A", true), ("B", false)] {
                profile_support::measure(&format!("{shape}-{n}-{tag}"), 1, "", || {
                    black_box(op(before));
                });
            }
            continue;
        }
        let run = |before, count| {
            let start = Instant::now();
            for _ in 0..count {
                black_box(op(before));
            }
            start.elapsed().as_nanos()
        };
        let mut count = 1;
        while run(false, count) < 2_000_000 && count < 1 << 20 {
            count *= 2;
        }
        for round in 0..8 {
            let order = if round % 2 == 0 { "ABBA" } else { "BAAB" };
            for phase in ["AA", "AB"] {
                print!("{shape},{n},{round},{phase},{order},{count}");
                for pos in order.bytes() {
                    let elapsed = run(phase == "AA" || pos == b'A', count);
                    print!(",{elapsed}");
                }
                println!();
            }
        }
    }
}
