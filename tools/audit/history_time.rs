//! Copied to owrt-tools/examples in a disposable archive by measure.py.
#[path = "../src/history.rs"]
mod history;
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
fn main() {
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
    let lookup = lookups();
    let clock = || cpu_clock::sample(std::process::id()).unwrap();
    for _ in 0..4 {
        black_box(lookup());
    }
    let start = clock();
    assert!(start.resolution_ns > 0);
    for _ in 0..60 {
        black_box(lookup());
    }
    let ns = clock().ns - start.ns;
    println!("history 60 {ns} {:.2}", ns as f64 / 60.);
}
