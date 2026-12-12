//! Single-process CPU profiles, not daemon latency or router measurements.
//! Run release binaries alternately on the same host; compare ns/operation.
//! Only in-memory fixtures are used. See docs/contracts/{logd,config-change-dispatch}.md.
use owrt_ubus::{convert, digest, json};
use owrt_uci::{parse, show::Show, Context};
use std::hint::black_box;

#[path = "../src/cpu_clock.rs"]
mod cpu_clock;
#[path = "../../../components/logd/src/frame.rs"]
mod frame;
#[path = "../../../components/logd/src/ring.rs"]
mod ring;

fn measure(label: &str, rounds: u32, mut run: impl FnMut()) {
    for _ in 0..rounds / 10 {
        run();
    }
    let clock = || cpu_clock::sample(std::process::id()).unwrap();
    let start = clock();
    for _ in 0..rounds {
        run();
    }
    let elapsed = clock().ns - start.ns;
    assert!(elapsed > start.resolution_ns * 1000);
    println!(
        "{label} {rounds} {elapsed} {:.2}",
        elapsed as f64 / rounds as f64
    );
}

fn main() {
    measure("loop", 10_000_000, || {
        black_box(());
    });
    for (n, rounds) in [(0, 100_000), (64, 80_000), (8192, 2000)] {
        let data = vec![b'x'; n];
        measure(&format!("md5-{n}"), rounds, || {
            black_box(digest::md5(black_box(&data)));
        });
    }

    // One named + anonymous sections of the same type, including byte lists.
    let config = format!(
        "config interface 'lan'\n option proto 'static'\n{}",
        "config interface\n option proto 'dhcp'\n list dns '192.0.2.1'\n list dns '2001:db8::1'\n"
            .repeat(4)
    );
    let mut ctx = Context::new();
    let index = parse::import(
        &mut ctx,
        &mut config.as_bytes(),
        Some("network"),
        None,
        true,
    )
    .unwrap()
    .unwrap();
    let package = &ctx.root[index];
    let mut out = Vec::new();
    measure("uci-show", 40_000, || {
        out.clear();
        Show::new(true, b" ").package(&mut out, black_box(package));
        black_box(&out);
    });
    let large = vec![b'x'; 1024];
    measure("uci-quote-1024", 40_000, || {
        out.clear();
        owrt_uci::show::print_value(&mut out, black_box(&large));
        black_box(&out);
    });

    let mut log = ring::Ring::new(16 * 1024);
    let mut line = [b'x'; ring::LINE_SIZE];
    line[..4].copy_from_slice(b"<14>");
    for i in 0..512 {
        let source = if i % 2 == 0 {
            ring::SOURCE_KLOG
        } else {
            ring::SOURCE_SYSLOG
        };
        let (priority, msg) = ring::normalize(&line[..96], source).unwrap();
        log.add(msg, priority, source, i);
    }
    assert!(log.list(0).count() >= 100);
    // Include both passes as in handle_read, not just iterator construction.
    for (count, rounds) in [(1, 100_000), (100, 15_000), (0, 12_000)] {
        measure(&format!("log-stream-{count}"), rounds, || {
            let count = black_box(count);
            let bytes = log.list(count).map(|r| frame::frame_len(r.size())).sum();
            let mut pending = Vec::with_capacity(bytes);
            for row in log.list(count) {
                frame::push_frame(&mut pending, &row);
            }
            assert_eq!(pending.len(), bytes);
            black_box(&pending);
        });
    }
    measure("log-table-100", 15_000, || {
        let count = black_box(100);
        let bytes = frame::REPLY_HEADER_LEN
            + log
                .list(count)
                .map(|r| frame::table_len(r.size()))
                .sum::<usize>();
        out.clear();
        out.reserve_exact(bytes);
        frame::push_reply_header(&mut out, bytes);
        for row in log.list(count) {
            frame::push_table(&mut out, &row);
        }
        assert_eq!(out.len(), bytes);
        black_box(&out);
    });

    let escaped = format!(r#"{{"data":"{}"}}"#, r#"line\npath\/dir\\"#.repeat(64));
    measure("json-escaped", 25_000, || {
        black_box(json::parse(black_box(&escaped)).unwrap());
    });
    // Include the crossover cost, not just a favorable wide-object case.
    for (name, n, step, rounds) in [
        ("small", 64, 1, 2500),
        ("promotion", 65, 1, 2500),
        ("mixed-promotion", 65, 37, 2500),
        ("reverse", 96, 1, 1800),
        ("wide", 256, 1, 1000),
        ("mixed-wide", 256, 73, 600),
    ] {
        let mut keys: Vec<_> = (0..n)
            .map(|i| i * step % n)
            .map(|i| format!(r#""host{i:03}":{i}"#))
            .collect();
        if name == "reverse" {
            keys.reverse();
        }
        let data = format!("{{{}}}", keys.join(","));
        measure(&format!("json-{name}"), rounds, || {
            black_box(json::parse(black_box(&data)).unwrap());
        });
    }
    let status = r#"{"interface":"wan","up":true,"uptime":1234,"dns-server":["192.0.2.1","2001:db8::1"],"data":{"leasetime":3600}}"#;
    let file = format!(r#"{{"data":"{}"}}"#, "x".repeat(1024));
    for (name, data) in [("status", status), ("file", &file)] {
        let value = json::parse(data).unwrap();
        let blob = convert::object_to_payload(&value);
        assert_eq!(convert::fields_to_json(&blob).unwrap(), value);
        measure(&format!("json-{name}"), 50_000, || {
            black_box(json::parse(black_box(data)).unwrap());
        });
        measure(&format!("blob-{name}"), 50_000, || {
            black_box(convert::object_to_payload(black_box(&value)));
        });
    }
}
