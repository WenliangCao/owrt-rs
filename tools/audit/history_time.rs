//! Copied to owrt-tools/examples in a disposable archive by measure.py.
#[path = "../src/history.rs"]
mod history;
#[path = "../src/bench/stats.rs"]
pub mod stats;
#[path = "../src/util.rs"]
pub mod util;
use std::hint::black_box;

pub fn lookups() -> impl Fn() -> String {
    let root = util::repo();
    let text = std::fs::read_to_string(root.join("docs/history/commit-map-20261020.txt")).unwrap();
    let row = text.lines().nth(text.lines().count() / 2).unwrap();
    let (old, new) = row.split_once(' ').unwrap();
    assert_eq!(history::resolve_commit(&root, old).unwrap(), new);
    let old = old.to_owned();
    move || history::resolve_commit(black_box(&root), black_box(&old)).unwrap()
}
#[path = "../../benchmark/src/cpu_clock.rs"]
mod cpu_clock;

pub fn report() -> serde_json::Value {
    serde_json::Value::Array(
        (0..256)
            .map(|i| {
                serde_json::json!({
                    "z": i,
                    "中": {"z": "\u{1f600}\n", "a": [[], {}, false, null]},
                    "é": {"k": "\u{0}\u{7f}", "b": 1},
                    "a": "ascii",
                })
            })
            .collect(),
    )
}

pub fn samples() -> Vec<i64> {
    let samples: Vec<i64> = (1..=100_000).collect();
    assert_eq!(
        stats::mean_samples(&samples).unwrap(),
        stats::Num::Float(50_000.5)
    );
    samples
}

pub fn means() -> impl Iterator<Item = (&'static str, u32, Vec<stats::Num>)> {
    [
        ("mean-21", 21, 400_000, false),
        ("mean-100000", 100_000, 80, false),
        ("mean-mixed-100000", 100_000, 25, true),
    ]
    .into_iter()
    .map(|(label, n, k, mixed)| {
        let mut values: Vec<_> = (1..=n).map(stats::Num::Int).collect();
        let expected = if mixed {
            *values.last_mut().unwrap() = stats::Num::Float(n as f64);
            stats::Num::Float((n + 1) as f64 / 2.)
        } else if n % 2 == 1 {
            stats::Num::Int((n + 1) / 2)
        } else {
            stats::Num::Float((n + 1) as f64 / 2.)
        };
        assert_eq!(stats::mean(&values).unwrap(), expected);
        (label, k, values)
    })
}

fn measure<T>(name: &str, n: u32, run: impl Fn() -> T) {
    let clock = || cpu_clock::sample(std::process::id()).unwrap();
    for _ in 0..(n / 15).max(1) {
        black_box(run());
    }
    let start = clock();
    assert!(start.resolution_ns > 0);
    for _ in 0..n {
        black_box(run());
    }
    let ns = clock().ns - start.ns;
    assert!(ns > 1000 * start.resolution_ns);
    println!("{name} {n} {ns} {:.2}", ns as f64 / f64::from(n));
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--verify-json") {
        let value = report();
        for s in [
            util::line_json,
            util::pretty_json,
            util::pretty_json_unicode,
            util::canonical_json,
        ] {
            println!("{}", s(&value));
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--verify-map") {
        let root = util::repo();
        let data =
            std::fs::read_to_string(root.join("docs/history/commit-map-20261020.txt")).unwrap();
        let mut count = 0;
        for row in data.lines().skip(1) {
            let (old, new) = row.split_once(' ').unwrap();
            assert_eq!(history::resolve_commit(&root, old).unwrap(), new);
            count += 1;
        }
        assert!(count != 0);
        println!("{count} mappings checked");
        return;
    }
    measure("history", 60, lookups());
    measure("hex-32", 50_000, || util::hex(black_box(&[0xb3; 32])));
    let value = report();
    measure("report-line", 180, || util::line_json(black_box(&value)));
    measure("report-canonical", 180, || {
        util::canonical_json(black_box(&value))
    });
    let samples = samples();
    measure("mean-samples-100000", 80, || {
        stats::mean_samples(black_box(&samples)).unwrap()
    });
    for (label, k, values) in means() {
        measure(label, k, || stats::mean(black_box(&values)).unwrap());
    }
}
