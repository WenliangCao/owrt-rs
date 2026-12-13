//! Diagnostic example installed only in a temporary source tree by bench.py.
#[path = "profile_support/mod.rs"]
mod profile;

use owrt_netifd::wireless::{self, Radio, Sub, Val, Vif};
use owrt_ubus::json;
use rustix::time::{clock_gettime, ClockId};
use std::hint::black_box;

fn option(key: &str, value: &str) -> (String, Val) {
    (key.into(), Val::Str(value.into()))
}

fn radio(n: usize) -> Radio {
    let vifs = (0..n)
        .map(|i| Vif {
            section: format!("ap{i}"),
            opts: vec![
                option("device", "radio0"),
                option("mode", "ap"),
                option("encryption", "psk2"),
                option("key", "synthetic-only"),
                option("ssid", &format!("lab {i}")),
                ("network".into(), Val::List(vec!["lan".into()])),
                option("isolate", "0"),
            ],
            radios: vec![0],
            vlans: if n == 1 {
                vec![]
            } else {
                vec![Sub {
                    section: format!("guest{i}"),
                    opts: vec![option("vid", "7"), option("name", "guest")],
                }]
            },
            stas: (0..if n == 1 { 0 } else { 4 })
                .map(|j| Sub {
                    section: format!("s{i}_{j}"),
                    opts: vec![option("key", "synthetic-key"), option("vid", "7")],
                })
                .collect(),
            ..Default::default()
        })
        .collect();
    Radio {
        name: "radio0".into(),
        opts: vec![
            option("type", "mac80211"),
            option("band", "5g"),
            option("phy", "phy0"),
            option("channel", "36"),
            option("htmode", "HE80"),
            option("country", "DE"),
        ],
        vifs,
        ..Default::default()
    }
}

fn cpu_ns() -> i64 {
    let t = clock_gettime(ClockId::ProcessCPUTime);
    t.tv_sec * 1_000_000_000 + t.tv_nsec
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let handlers = wireless::discover(std::path::Path::new(&args[1]));
    assert_eq!(handlers.len(), 1);
    let work = &args[2];
    let input = radio(if work == "dense" { 4 } else { 1 });
    let count = args[3].parse::<u64>().unwrap();
    let project = || {
        #[cfg(not(feature = "wireless-native"))]
        let generation = json::parse(&wireless::handler_json(&input, &handlers, "{}")).unwrap();
        #[cfg(feature = "wireless-native")]
        let generation = wireless::Generation::project(&input, &handlers, &[]);
        generation
    };
    let value = project();
    #[cfg(not(feature = "wireless-native"))]
    let data = wireless::handler_value_json(&value);
    #[cfg(feature = "wireless-native")]
    let data = value.external_json("{}");
    assert_eq!(
        json::parse(&data).unwrap(),
        json::parse(&wireless::handler_json(&input, &handlers, "{}")).unwrap()
    );
    let action = || {
        if work == "floor" {
            black_box(&input);
        } else {
            black_box(project());
        }
    };
    profile::measure(work, count, "", action);
    let begin = cpu_ns();
    for _ in 0..count {
        action();
    }
    let elapsed = cpu_ns() - begin;
    println!("{:.2}", elapsed as f64 / count as f64);
    println!("{data}");
}
