//! Requested live bytes and allocation calls in single-process JSON and reply fixtures.
//! Run separately from host_paths: bookkeeping itself changes CPU cost.
//! No allocator metadata, internal realloc copies, stack, or RSS are counted.

#[path = "../../../components/ubusd/examples/heap_support/mod.rs"]
mod heap;
use owrt_ubus::json::{self, Json};
use std::hint::black_box;

mod reply_cases;

fn measure<T>(name: &str, run: impl Fn() -> T) {
    drop(black_box(run()));
    let start = heap::live();
    heap::reset_peak();
    heap::reset_calls();
    let value = black_box(run());
    let retained = heap::live() - start;
    let peak = heap::peak() - start;
    let (allocs, reallocs) = heap::calls();
    drop(value);
    assert_eq!(heap::live(), start);
    println!("{name},{retained},{peak},{allocs},{reallocs}");
}

fn main() {
    println!("case,retained,peak,allocations,reallocations");
    for width in [8, 16, 17, 24, 26, 27, 28, 32, 64, 65, 96, 128, 256, 1024] {
        let keys = (0..width)
            .map(|i| i * 37 % width)
            .map(|i| format!(r#""host{i:03}":{i}"#))
            .collect::<Vec<_>>();
        let data = format!("{{{}}}", keys.join(","));
        let Json::Object(entries) = json::parse(&data).unwrap() else {
            unreachable!();
        };
        assert_eq!(entries.len(), width);
        drop(entries);
        measure(&format!("mixed-{width}"), || {
            json::parse(black_box(&data)).unwrap()
        });
    }
    for size in [80, 1024, 8192] {
        let value = Json::Str("x".repeat(size));
        measure(&format!("compact-{size}"), || {
            black_box(&value).to_compact()
        });
    }
    for (name, reply) in reply_cases::cases() {
        measure(&name, || black_box(&reply).fields_view());
    }
}
