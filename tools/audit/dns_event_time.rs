use dnsmasq_rs::dns::daemon::audit;
use rustix::time::{clock_getres, clock_gettime, ClockId};
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--verify") {
        audit::verify();
        return;
    }
    let clock = ClockId::ProcessCPUTime;
    let resolution = std::time::Duration::try_from(clock_getres(clock))
        .unwrap()
        .as_nanos();
    let ns = || {
        std::time::Duration::try_from(clock_gettime(clock))
            .unwrap()
            .as_nanos()
    };
    audit::profile(|name, n, run| {
        for _ in 0..n / 10 {
            run();
        }
        let start = ns();
        for _ in 0..n {
            run();
        }
        let elapsed = ns() - start;
        assert!(resolution > 0 && elapsed > 1000 * resolution);
        println!(
            "dns-{name} {n} {elapsed} {:.2}",
            elapsed as f64 / f64::from(n)
        );
    });
}
