use dnsmasq_rs::dns::daemon::audit;
#[path = "../../ubusd/examples/heap_support/mod.rs"]
mod heap;
fn main() {
    println!("case,retained,peak,allocs,reallocs,capacity");
    audit::profile(|name, _, run| {
        let start = heap::live();
        heap::reset_calls();
        heap::reset_peak();
        let answers = run();
        let peak = heap::peak() - start;
        let retained = heap::live() - start;
        let (allocs, reallocs) = heap::calls();
        let capacity: usize = answers.iter().map(|res| res.packet.capacity()).sum();
        drop(answers);
        assert_eq!(heap::live(), start);
        println!("{name},{retained},{peak},{allocs},{reallocs},{capacity}");
    });
}
