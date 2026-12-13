mod dhcp_cases;
use rustix::time::{clock_getres, clock_gettime, ClockId};
fn measure<T>(name: &str, n: u32, mut run: impl FnMut() -> T) {
    let clock = ClockId::ProcessCPUTime;
    let ns = || {
        std::time::Duration::try_from(clock_gettime(clock))
            .unwrap()
            .as_nanos()
    };
    let tick = std::time::Duration::try_from(clock_getres(clock))
        .unwrap()
        .as_nanos();
    for _ in 0..(n / 10).max(1) {
        std::hint::black_box(run());
    }
    let start = ns();
    for _ in 0..n {
        std::hint::black_box(run());
    }
    let elapsed = ns() - start;
    assert!(tick > 0 && elapsed > 1000 * tick);
    println!("{name} {n} {elapsed} {:.2}", elapsed as f64 / f64::from(n));
}
fn main() {
    dhcp_cases::run()
}
