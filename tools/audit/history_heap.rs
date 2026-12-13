//! Keep allocator instrumentation out of the CPU sample.
#[expect(dead_code, reason = "reuse just the fixture, not its timing loop")]
mod history_time;
use history_time::{lookups, util};
use std::hint::black_box;
#[path = "../../../components/ubusd/examples/heap_support/mod.rs"]
mod heap;
fn measure<T>(name: &str, run: impl Fn() -> T) {
    let start = heap::live();
    heap::reset_calls();
    heap::reset_peak();
    let value = black_box(run());
    let peak = heap::peak() - start;
    let retained = heap::live() - start;
    let (allocs, reallocs) = heap::calls();
    drop(value);
    assert_eq!(heap::live(), start);
    println!("{name},{retained},{peak},{allocs},{reallocs}");
}
fn main() {
    measure("history", lookups());
    measure("hex-32", || util::hex(black_box(&[0xb3; 32])));
    let value = history_time::report();
    measure("report-line", || util::line_json(black_box(&value)));
    measure("report-canonical", || {
        util::canonical_json(black_box(&value))
    });
    let samples = history_time::samples();
    measure("mean-samples-100000", || {
        history_time::stats::mean_samples(black_box(&samples)).unwrap()
    });
    for (label, _, values) in history_time::means() {
        measure(label, || {
            history_time::stats::mean(black_box(&values)).unwrap()
        });
    }
    // Count live bytes after keep, explicit removal and release of the returned path.
    let start = heap::live();
    let dir = util::TempDir::try_new("audit-temp-dir").unwrap();
    let len = dir.path().as_os_str().len();
    let kept = dir.keep();
    std::fs::remove_dir(&kept).unwrap();
    drop(kept);
    let delta = heap::live() - start;
    eprintln!("tempdir path length {len}, residual live bytes {delta}");
}
