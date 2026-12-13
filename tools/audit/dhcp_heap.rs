mod dhcp_cases;
#[path = "../../ubusd/examples/heap_support/mod.rs"]
mod heap;
fn measure<T>(name: &str, _: u32, mut run: impl FnMut() -> T) {
    drop(run());
    let start = heap::live();
    heap::reset_calls();
    heap::reset_peak();
    let value = std::hint::black_box(run());
    let peak = heap::peak() - start;
    let retained = heap::live() - start;
    let (allocs, reallocs) = heap::calls();
    drop(value);
    assert_eq!(heap::live(), start);
    println!("{name},{retained},{peak},{allocs},{reallocs}");
}
fn main() {
    println!("case,retained,peak,allocs,reallocs");
    dhcp_cases::run()
}
