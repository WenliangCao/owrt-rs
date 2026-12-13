//! Keep allocator instrumentation out of the CPU sample.
#[expect(dead_code, reason = "reuse just the fixture, not its timing loop")]
mod history_time;
use history_time::{lookups, util};
use std::hint::black_box;
#[path = "../../../components/ubusd/examples/heap_support/mod.rs"]
mod heap;
fn main() {
    let lookup = lookups();
    let start = heap::live();
    heap::reset_calls();
    heap::reset_peak();
    let value = black_box(lookup());
    let peak = heap::peak() - start;
    let retained = heap::live() - start;
    let (allocs, reallocs) = heap::calls();
    drop(value);
    assert_eq!(heap::live(), start);
    println!("history,{retained},{peak},{allocs},{reallocs}");
}
