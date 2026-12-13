//! Differential/measurement entry for tools/testsrc/odhcp6c/verify.py.
//! Deliberately absent from production; no conditional code in the driver.
use super::*;
use crate::config::{Config, RaPolicy};
use crate::event::View;
use crate::ra::{Interface, RouterState};
use crate::wire::{hex, unhex};
use std::fmt::Write as _;
use std::fs;
use std::hint::black_box;

fn setup(now: Time, pd: bool, info: bool) -> Client {
    let mut args = Vec::new();
    if pd {
        args.push("-P56")
    }
    if info {
        args.push("-Nnone")
    }
    args.push("wan6");
    let mut d = Config::parse(args.into_iter().map(str::to_owned))
        .unwrap()
        .dhcp;
    d.retry[Exchange::Solicit as usize].delay = 0;
    d.retry[Exchange::Info as usize].delay = 0;
    let id = Identity::new("wan6", &d, [2, 0, 0, 0, 0, 1], "router.test");
    Client::new(now, d, id)
}
const SOURCE: Ipv6Addr = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
const LINK: Interface = Interface {
    id: 1u64.to_be_bytes(),
    point_to_point: false,
};
fn show(out: &mut String, client: &Client, ra: &RouterState, now: Time, action: Action) {
    let b = View::new(client, ra).blob(now, client.label());
    writeln!(out, "B {}", hex(b.payload())).unwrap();
    writeln!(out, "E /lib/netifd/dhcpv6.script wan6 {}", action.name()).unwrap();
    let mut fields: Vec<_> = View::new(client, ra)
        .env(now)
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    fields.sort_unstable();
    for field in fields {
        writeln!(out, "{field}").unwrap()
    }
    out.push_str(".\n");
}
fn trace(input: &str) -> String {
    let mut now = Time(1_000_000);
    let mut c = setup(now, false, false);
    let mut policy = RaPolicy::default();
    let mut ra = RouterState::default();
    let mut out = String::new();
    let mut packet = Vec::new();
    let mut entropy = || Ok([1, 2, 3, 4, 0, 0, 0, 0]);
    for line in input.lines() {
        let mut fields = line.split_whitespace();
        let kind = fields.next().unwrap();
        let n: u32 = fields.next().unwrap().parse().unwrap();
        let data = fields.next().unwrap();
        match kind {
            "Z" => {
                now = Time(1_000_000);
                c = setup(now, false, false);
                ra = RouterState::default();
                policy.holdoff = n;
                policy.limit_dns = data == "1";
            }
            "R" => {
                now = Time(1_000_000 + 1000 * u64::from(n));
                let changed = ra
                    .receive(now, SOURCE, 255, &unhex(data, 1500).unwrap(), LINK, policy)
                    .unwrap()
                    .changed;
                writeln!(out, "R {}", u8::from(changed)).unwrap();
                show(&mut out, &c, &ra, now, Action::Router);
            }
            "S" | "P" | "M" => {
                if kind == "S" {
                    c = setup(now, data == "1", n == 11)
                }
                let msg = Exchange::POLICIES
                    .into_iter()
                    .map(|(_, msg)| msg)
                    .find(|m| u32::from(m.number()) == n)
                    .unwrap();
                if kind == "M" {
                    c.renew(now)
                }
                if kind == "M"
                    || matches!(msg, Exchange::Solicit | Exchange::Request | Exchange::Info)
                {
                    let step = c.drive(now, &mut entropy, &mut packet).unwrap();
                    assert!(
                        matches!(step,Step::Send(tx) if tx.kind==msg),
                        "{n} {step:?}"
                    );
                } else {
                    c.packet(msg, Xid([1, 2, 3]), now, now, &mut packet);
                }
                writeln!(out, "P {}", hex(&packet)).unwrap();
            }
            "D" => {
                let raw = unhex(data, 1536).unwrap();
                let action = c.receive(now, SOURCE, Ipv6Addr::LOCALHOST, &raw);
                let accepted =
                    action.is_some() || n == 1 && matches!(c.phase, Phase::Request { .. });
                writeln!(out, "D {}", u8::from(accepted)).unwrap();
                if let Some(action) = action {
                    show(&mut out, &c, &ra, now, action);
                }
            }
            _ => panic!("unknown fixture kind {kind}"),
        }
    }
    out
}
fn process_ns() -> u64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}
fn bench(scenario: u32, count: u32) -> String {
    let mut now = Time(1_000_000);
    let policy = RaPolicy {
        holdoff: 60,
        ..Default::default()
    };
    let mut raw = vec![134, 0, 0, 0, 64, 0, 7, 8, 0, 0, 0, 0, 0, 0, 0, 0];
    if scenario == 5 {
        raw.extend_from_slice(&[
            25, 3, 0, 0, 0, 0, 3, 132, 32, 1, 13, 184, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 83,
        ]);
        raw.extend_from_slice(&[
            31, 3, 0, 0, 0, 0, 3, 132, 3, 108, 97, 98, 4, 116, 101, 115, 116, 0, 0, 0, 0, 0, 0, 0,
        ]);
    }
    let mut ra = RouterState::default();
    ra.receive(now, SOURCE, 255, &raw, LINK, policy).unwrap();
    let c = setup(now, true, false);
    let mut packet = Vec::with_capacity(256);
    let mut changed = 0u32;
    // The test-only link wrappers recognize two unique allocation sizes.
    // Marker traffic and test-harness startup/teardown are out of scope.
    let instrument = std::env::var_os("ODHCP6C_ALLOCATIONS").is_some();
    if instrument {
        drop(black_box(Vec::<u8>::with_capacity(65_521)));
    }
    let start = process_ns();
    for _ in 0..count {
        if scenario == 9 {
            black_box(raw.clone());
        } else if scenario == 2 {
            c.packet(Exchange::Solicit, Xid([1, 2, 3]), now, now, &mut packet);
            changed += black_box(&packet).len() as u32;
        } else {
            if scenario == 1 || scenario == 4 {
                now = now.later(60000)
            }
            if scenario == 3 || scenario == 5 {
                now = now.later(10000)
            }
            if scenario == 4 {
                raw[5] ^= 8
            }
            let u = ra
                .receive(now, SOURCE, 255, black_box(&raw), LINK, policy)
                .unwrap();
            changed += u32::from(u.changed);
        }
    }
    let elapsed = process_ns() - start;
    if instrument {
        drop(black_box(Vec::<u8>::with_capacity(65_519)));
    }
    black_box(ra);
    format!("{scenario} {count} {changed} {elapsed}\n")
}
#[test]
#[ignore = "run tools/testsrc/odhcp6c/verify.py with the pinned C sources"]
fn offline_reference() {
    let source = std::env::var("ODHCP6C_CASES").unwrap();
    let output = if let Some(spec) = source.strip_prefix("bench:") {
        let (scenario, count) = spec.split_once(':').unwrap();
        bench(scenario.parse().unwrap(), count.parse().unwrap())
    } else {
        trace(&fs::read_to_string(source).unwrap())
    };
    fs::write(std::env::var_os("ODHCP6C_RESULT").unwrap(), output).unwrap();
}

/// The pinned getopt entry followed by the pinned initial packet writer
/// supplies the independent fixture (see tools/testsrc/odhcp6c/cli.c).
#[test]
fn netifd_argument_to_first_packet() {
    fn mode(m: Mode) -> u8 {
        match m {
            Mode::None => 0,
            Mode::Try => 1,
            Mode::Force => 2,
        }
    }
    let records = include_str!("../fixtures/cli.tsv");
    assert_eq!(records.lines().count(), 18);
    for row in records.lines() {
        let mut fields = row.split('\t');
        let args = fields.next().unwrap();
        let wanted_policy = fields.next().unwrap();
        let wanted_packet = fields.next().unwrap().strip_prefix("P ").unwrap();
        assert!(fields.next().is_none());
        let c = Config::parse(args.split_ascii_whitespace().map(str::to_owned))
            .unwrap_or_else(|| panic!("rejected valid upstream case {args}"));
        let mut d = c.dhcp;
        let policy = format!(
            "{} {} {} {} {} {} {} {} {} {} {}",
            mode(d.na),
            mode(d.pd),
            u8::from(d.release),
            u8::from(d.slaac),
            u8::from(d.stateful_only),
            u8::from(d.strict_7550),
            d.class,
            d.priority,
            d.retry[Exchange::Solicit as usize].maximum,
            c.level,
            u8::from(d.ignore_unicast)
        );
        assert_eq!(policy, wanted_policy, "policy {args}");
        d.retry[Exchange::Solicit as usize].delay = 0;
        d.retry[Exchange::Info as usize].delay = 0;
        let id = Identity::new(&c.device, &d, [2, 0, 0, 0, 0, 1], "router.test");
        let mut client = Client::new(Time(0), d, id);
        let mut packet = Vec::new();
        let step = client
            .drive(Time(0), &mut || Ok([1, 2, 3, 4, 0, 0, 0, 0]), &mut packet)
            .unwrap();
        assert!(matches!(step, Step::Send(_)));
        assert_eq!(hex(&packet), wanted_packet, "initial packet {args}");
    }
}
