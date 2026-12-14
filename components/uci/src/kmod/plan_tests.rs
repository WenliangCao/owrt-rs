//! Small exhaustive state space; the independent reference computes two
//! least fixed points rather than replaying the implementation's queue.
use super::*;
use crate::kmod::{Applet, Snapshot};
use std::path::PathBuf;

const N: usize = 3;
const MASK: usize = (1 << N) - 1;

fn names(bits: usize) -> impl Iterator<Item = usize> {
    (0..N).filter(move |i| bits & (1 << i) != 0)
}

fn edges(graph: usize, vertex: usize) -> usize {
    graph >> (vertex * N) & MASK
}

fn reference(graph: usize, roots: usize, failures: usize) -> (usize, usize) {
    // At most N strict inclusions of subsets of N vertices.
    let mut reachable = roots;
    for _ in 0..N {
        reachable |= names(reachable).fold(0, |set, v| set | edges(graph, v));
    }
    let mut ready = 0;
    for _ in 0..N {
        ready |= names(reachable & !failures)
            .filter(|&v| edges(graph, v) & !ready == 0)
            .fold(0, |set, v| set | 1 << v);
    }
    (reachable, ready)
}

fn fixture(graph: usize, roots: usize) -> (Catalog, Plan, Log) {
    let mut catalog = Catalog::default();
    let mut plan = Plan::default();
    let log = Log {
        applet: Applet::Probe,
        verbose: false,
    };
    for v in 0..N {
        let deps = names(edges(graph, v))
            .map(|d| d.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let file = FileModule {
            path: PathBuf::from(v.to_string()),
            options: None,
            snapshot: Snapshot::default(),
            phase: Phase::Available,
            deps: deps.as_bytes().into(),
        };
        catalog
            .register(
                v.to_string().into_bytes().into_boxed_slice(),
                State::File(Box::new(file)),
                format!("depends={deps}\0").as_bytes(),
            )
            .unwrap();
    }
    for v in names(roots) {
        plan.select(&mut catalog, Id(v), None);
        plan.select(&mut catalog, Id(v), None);
    }
    (catalog, plan, log)
}

#[test]
fn all_three_vertex_graphs_roots_and_permanent_failures() {
    for graph in 0..(1 << (N * N)) {
        for roots in 0..=MASK {
            for failures in 0..=MASK {
                let (reachable, expected) = reference(graph, roots, failures);
                let (mut catalog, mut plan, log) = fixture(graph, roots);
                let mut loaded = 0;
                let mut attempts = [0; N];
                plan.execute(&mut catalog, &log, true, |file| {
                    let v: usize = file.path.to_str().unwrap().parse().unwrap();
                    attempts[v] += 1;
                    assert!(attempts[v] <= 2 * N + 2);
                    assert_ne!(reachable & (1 << v), 0);
                    assert_eq!(loaded & (1 << v), 0, "double insertion");
                    assert_eq!(edges(graph, v) & !loaded, 0, "premature insertion");
                    if failures & (1 << v) != 0 {
                        return false;
                    }
                    loaded |= 1 << v;
                    true
                })
                .unwrap();
                assert_eq!(
                    loaded, expected,
                    "graph={graph} roots={roots} failed={failures}"
                );
                assert_eq!(
                    plan.active.len(),
                    (reachable & !expected).count_ones() as usize
                );
                assert!(plan.edges <= N * N);
            }
        }
    }
}

#[test]
fn an_immediate_barrier_does_not_retry_until_the_final_wave() {
    let (mut catalog, mut plan, log) = fixture(0, 1);
    let mut calls = 0;
    plan.execute(&mut catalog, &log, false, |_| {
        calls += 1;
        false
    })
    .unwrap();
    assert_eq!(calls, 1);
    plan.select(&mut catalog, Id(0), Some(b"last=1"));
    plan.execute(&mut catalog, &log, false, |_| panic!("early retry"))
        .unwrap();
    plan.execute(&mut catalog, &log, true, |file| {
        calls += 1;
        assert_eq!(file.options.as_deref(), Some(&b"last=1"[..]));
        true
    })
    .unwrap();
    assert_eq!(calls, 2);
    assert!(plan.active.is_empty());
    plan.select(&mut catalog, Id(0), None);
    plan.execute(&mut catalog, &log, true, |_| panic!("duplicate load"))
        .unwrap();
}

#[test]
fn builtin_dependencies_are_satisfied_not_reclassified_as_files() {
    let (mut catalog, mut plan, log) = fixture(2, 1);
    catalog.items[1].state = State::Builtin;
    let mut calls = 0;
    plan.execute(&mut catalog, &log, true, |file| {
        assert_eq!(file.path, std::path::Path::new("0"));
        calls += 1;
        true
    })
    .unwrap();
    assert_eq!(calls, 1);
    assert!(matches!(catalog.items[1].state, State::Builtin));
    assert!(plan.active.is_empty());
}

#[test]
fn diagnostics_follow_depth_first_order_once_for_all_three_vertex_graphs() {
    // Independent, depth <= 3 reference. Two missing markers per vertex
    // distinguish entering a subtree from returning to the parent's list.
    fn walk(graph: usize, v: usize, seen: &mut [bool; N], expected: &mut Vec<Vec<u8>>) {
        if std::mem::replace(&mut seen[v], true) {
            return;
        }
        expected.push(format!("before{v}").into_bytes());
        for child in names(edges(graph, v)) {
            walk(graph, child, seen, expected);
        }
        expected.push(format!("after{v}").into_bytes());
    }

    for graph in 0..(1 << (N * N)) {
        let (mut catalog, _, _) = fixture(graph, 0);
        let mut requests = Vec::new();
        for (v, item) in catalog.items.iter_mut().enumerate() {
            let State::File(file) = &mut item.state else {
                unreachable!()
            };
            let mut labels = vec![format!("before{v}")];
            let mut needs = vec![Need::Missing];
            for child in names(edges(graph, v)) {
                labels.push(child.to_string());
                needs.push(Need::Known(Id(child)));
            }
            labels.push(format!("after{v}"));
            needs.push(Need::Missing);
            file.deps = labels.join(",").into_bytes().into();
            requests.push(Request { id: Id(v), needs });
        }
        for roots in 0..=MASK {
            // Match the root prefix produced by the discovery queue,
            // deliberately reversing the caller's root order.
            requests.sort_by_key(|r| (roots & (1 << r.id.0) == 0, std::cmp::Reverse(r.id.0)));
            let mut actual = Vec::new();
            report_missing(
                &catalog,
                roots.count_ones() as usize,
                &mut requests,
                |name| {
                    actual.push(name.to_vec());
                },
            );
            let mut seen = [false; N];
            let mut expected = Vec::new();
            for root in names(roots) {
                walk(graph, root, &mut seen, &mut expected);
            }
            assert_eq!(actual, expected, "graph={graph} roots={roots}");
        }
    }
}
