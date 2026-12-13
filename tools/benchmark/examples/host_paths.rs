//! Single-process CPU profiles, not daemon latency or router measurements.
//! Run release binaries alternately on the same host; compare ns/operation.
//! Only in-memory fixtures are used. See docs/contracts/{logd,config-change-dispatch}.md.
use owrt_ubus::{convert, digest, json};
use owrt_uci::{parse, show::Show, Context};
use std::hint::black_box;

mod reply_cases;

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

fn log_reads(profile: &str, capacity: usize, rows: u64, kernel: Option<u64>, iterations: [u32; 3]) {
    let mut log = ring::Ring::new(capacity.try_into().unwrap());
    let mut line = [b'x'; ring::LINE_SIZE];
    line[..4].copy_from_slice(b"<14>");
    for i in 0..rows {
        let source = if kernel.map_or(i % 2 == 0, |count| i < count) {
            ring::SOURCE_KLOG
        } else {
            ring::SOURCE_SYSLOG
        };
        let (priority, msg) = ring::normalize(&line[..96], source).unwrap();
        log.add(msg, priority, source, i);
    }
    let retained = log.list(0).count() as u64;
    assert_eq!(retained, rows.min(capacity as u64 / 128 - 2));
    for count in [0, 1, 100] {
        let take = if count == 0 { retained } else { count };
        assert!(log
            .list(count as i64)
            .map(|record| u64::from(record.id))
            .eq(rows - take..rows));
    }
    // Include both passes as in handle_read, not just iterator construction.
    for (count, rounds) in [1, 100, 0].into_iter().zip(iterations) {
        measure(&format!("log{profile}-stream-{count}"), rounds, || {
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
    let mut out = Vec::new();
    measure(&format!("log{profile}-table-100"), iterations[1], || {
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

    log_reads("", 16 * 1024, 512, None, [100_000, 15_000, 12_000]);
    // v0.3.2: 2 MiB ring, 653 boot messages including 267 kernel records.
    // Model the counts, not actual content or order. Also fill twice with the
    // same synthetic 128-byte slots to separate tail and full-history costs.
    log_reads(
        "-boot",
        2048 * 1024,
        653,
        Some(267),
        [100_000, 15_000, 1_800],
    );
    log_reads("-wrapped", 2048 * 1024, 32_768, None, [10_000, 1_000, 72]);

    let escaped = format!(r#"{{"data":"{}"}}"#, r#"line\npath\/dir\\"#.repeat(64));
    measure("json-escaped", 25_000, || {
        black_box(json::parse(black_box(&escaped)).unwrap());
    });
    // Include the crossover cost, not just a favorable wide-object case.
    for (name, n, step, rounds) in [
        ("mixed-16", 16, 7, 10000),
        ("mixed-17", 17, 7, 10000),
        ("mixed-24", 24, 7, 7000),
        ("mixed-26", 26, 7, 7000),
        ("mixed-27", 27, 7, 7000),
        ("mixed-28", 28, 9, 7000),
        ("same-tail-17", 17, 7, 10000),
        ("same-tail-24", 24, 7, 7000),
        ("mixed-32", 32, 7, 6000),
        ("mixed-48", 48, 37, 4000),
        ("small", 64, 1, 2500),
        ("promotion", 65, 1, 2500),
        ("mixed-promotion", 65, 37, 2500),
        ("mixed-80", 80, 37, 2000),
        ("mixed-96", 96, 37, 1800),
        ("mixed-128", 128, 37, 1200),
        ("reverse", 96, 1, 1800),
        ("shared-start", 65, 37, 2000),
        ("shared-end", 65, 37, 2000),
        ("shared-both", 65, 37, 2000),
        ("updates", 65, 37, 1200),
        ("wide", 256, 1, 1000),
        ("mixed-wide", 256, 73, 600),
    ] {
        let mut keys: Vec<_> = (0..n)
            .map(|i| i * step % n)
            .map(|i| match name {
                "same-tail-17" | "same-tail-24" => format!(r#""h{i:03}lan":{i}"#),
                "shared-start" => format!(r#""network.interface.bridge.{i:03}":{i}"#),
                "shared-end" => format!(r#""lan{i:03}.dhcp.label-end":{i}"#),
                "shared-both" => format!(r#""network.interface.{i:03}.dhcp.label-end":{i}"#),
                _ => format!(r#""host{i:03}":{i}"#),
            })
            .collect();
        if name == "reverse" {
            keys.reverse();
        }
        if name == "updates" {
            keys.extend((0..n).map(|i| format!(r#""host{i:03}":true"#)));
        }
        let data = format!("{{{}}}", keys.join(","));
        let json::Json::Object(entries) = json::parse(&data).unwrap() else {
            unreachable!();
        };
        // A non-coprime step would quietly reduce the measured cardinality.
        assert_eq!(entries.len(), n);
        if name == "updates" {
            assert!(entries.iter().all(|(_, v)| *v == json::Json::Bool(true)));
        }
        drop(entries);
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
        measure(&format!("compact-{name}"), 50_000, || {
            black_box(black_box(&value).to_compact());
        });
        measure(&format!("blob-{name}"), 50_000, || {
            black_box(convert::object_to_payload(black_box(&value)));
        });
    }
    for (name, reply) in reply_cases::cases() {
        measure(&name, 150_000, || {
            black_box(black_box(&reply).fields_view());
        });
    }
}
