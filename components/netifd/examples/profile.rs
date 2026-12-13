//! Costs of the actual status projection and kernel counter readers.
//! No event loop or ubus transport is included. The interface-list fixture
//! compares explicit clones with borrowing, but excludes global PD reconstruction.
use owrt_netifd::{clock, device, ethtool, interface, sys, ubus, wireless};
#[path = "../../rpcd/examples/profile_support/mod.rs"]
mod profile_support;
#[path = "../src/resolver.rs"]
mod resolver;

use owrt_ubus::blob::{self, BlobBuf};
use std::hint::black_box;

// Retain the old allocating counter reader only as a diagnostic comparison.
fn dev_sysfs(ifname: &str, attr: &str) -> std::io::Result<String> {
    Ok(
        std::fs::read_to_string(format!("/sys/class/net/{ifname}/{attr}"))?
            .trim()
            .to_string(),
    )
}

fn interface(index: usize) -> interface::Interface {
    let mut i = interface::Interface::new(&format!("interface{index:03}"));
    i.state = interface::State::Up;
    i.available = true;
    i.autostart = true;
    i.proto = Some("static".into());
    i.device = Some("br-profile".into());
    i.l3_device = i.device.clone();
    i.started_at = Some(60);
    i.proto_ip
        .addresses
        .push(interface::Address::new("192.0.2.1".parse().unwrap(), 24));
    i.proto_ip
        .addresses
        .push(interface::Address::new("2001:db8::1".parse().unwrap(), 64));
    i
}

fn main() {
    let n = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "1000".into())
        .parse()
        .unwrap();
    let filter = std::env::args().nth(2).unwrap_or_default();
    if filter == "resolver-oracle" {
        oracle_resolver();
        return;
    }
    println!("stage,iterations,ns_per_op,allocations,reallocations,allocated_bytes");
    if filter == "resolver" {
        profile_resolver(n);
        return;
    }
    let mut reply = BlobBuf::with_capacity(1024);
    profile_support::measure("reply_take_default", n, &filter, || {
        let mut b = std::mem::take(&mut reply);
        black_box(&reply);
        black_box(b.payload());
        b.reset_bounded(64 * 1024);
        reply = b;
    });
    let mut reply = Some(BlobBuf::with_capacity(1024));
    profile_support::measure("reply_take_option", n, &filter, || {
        let mut b = reply.take().unwrap_or_default();
        black_box(&reply);
        black_box(b.payload());
        b.reset_bounded(64 * 1024);
        reply = Some(b);
    });
    profile_support::measure("wireless_empty_json_blob", n, &filter, || {
        let text = wireless::status_json(&[], &[], wireless::RadioState::default(), &[]);
        let mut b = reply.take().unwrap();
        wireless::json_text_into_blob(&mut b, black_box(&text));
        black_box(b.payload());
        b.reset_bounded(64 * 1024);
        reply = Some(b);
    });
    // When run in the image namespace these are the captured configuration
    // and image handler schemas; neither setup nor radio reconfiguration runs.
    if let Some(confdir) = std::env::args().nth(3) {
        let handlerdir = std::env::args().nth(4).expect("wireless handler directory");
        let handlers = wireless::discover(std::path::Path::new(&handlerdir));
        let radios = wireless::load(&confdir, &handlers);
        assert!(
            !radios.is_empty(),
            "wireless profile requires nonempty config"
        );
        let state = wireless::RadioState::default();
        let mut expected = BlobBuf::new();
        wireless::json_text_into_blob(
            &mut expected,
            &wireless::status_json(&radios, &handlers, state, &[]),
        );
        let mut b = BlobBuf::new();
        for radio in &radios {
            wireless::status_into_blob(&mut b, radio, &handlers, state, &[]);
        }
        assert_eq!(b.payload(), expected.payload());
        b.reset();
        profile_support::measure("wireless_config_json_blob", n, &filter, || {
            let text = wireless::status_json(&radios, &handlers, state, &[]);
            wireless::json_text_into_blob(&mut b, black_box(&text));
            black_box(b.payload());
            b.reset_bounded(64 * 1024);
        });
        profile_support::measure("wireless_config_blob", n, &filter, || {
            for radio in &radios {
                wireless::status_into_blob(&mut b, radio, &handlers, state, &[]);
            }
            black_box(b.payload());
            b.reset_bounded(64 * 1024);
        });
    }
    for count in [2, 32, 64, 128] {
        let interfaces: Vec<_> = (0..count).map(interface).collect();
        let times: Vec<_> = interfaces.iter().map(|i| (i.name.clone(), 60u64)).collect();
        let mut objects = ubus::Objects::default();
        objects.per_interface = interfaces
            .iter()
            .enumerate()
            .map(|(n, i)| (i.name.clone(), 100 + n as u32))
            .collect();
        let name = interfaces.last().unwrap().name.as_str();
        profile_support::measure(&format!("lookup_object_{count}"), n, &filter, || {
            black_box(objects.route(black_box(100 + count as u32 - 1)));
        });
        profile_support::measure(
            &format!("lookup_interface_linear_{count}"),
            n,
            &filter,
            || {
                black_box(
                    black_box(&interfaces)
                        .iter()
                        .find(|i| i.name == black_box(name)),
                );
            },
        );
        profile_support::measure(
            &format!("lookup_interface_partition_{count}"),
            n,
            &filter,
            || {
                let at =
                    black_box(&interfaces).partition_point(|i| i.name.as_str() < black_box(name));
                black_box(interfaces.get(at).filter(|i| i.name == name));
            },
        );
        profile_support::measure(&format!("lookup_uptime_linear_{count}"), n, &filter, || {
            black_box(
                black_box(&times)
                    .iter()
                    .find(|(key, _)| key == black_box(name))
                    .map(|(_, time)| clock::now().saturating_sub(*time) as u32)
                    .unwrap_or(0),
            );
        });
        profile_support::measure(
            &format!("lookup_interface_current_{count}"),
            n,
            &filter,
            || {
                black_box(interface::find_by_name(
                    black_box(&interfaces),
                    black_box(name),
                ));
            },
        );
        profile_support::measure(
            &format!("lookup_uptime_current_{count}"),
            n,
            &filter,
            || {
                black_box(black_box(interfaces.last().unwrap()).current_uptime());
            },
        );
    }
    let iface = interface(0);
    profile_support::measure("interface_clone", n, &filter, || {
        black_box(black_box(&iface).clone());
    });
    profile_support::measure("interface_status_static", n, &filter, || {
        let mut b = BlobBuf::with_capacity(1024);
        iface.dump_status_with(&mut b, 60, &iface.proto_ip.prefixes);
        black_box(b.payload());
    });
    for count in [2, 32, 64, 128] {
        let interfaces: Vec<_> = (0..count).map(interface).collect();
        profile_support::measure(
            &format!("interface_dump_snapshots_{count}"),
            n,
            &filter,
            || {
                let mut b = BlobBuf::with_capacity(1024);
                let arr = b.msg_open_array("interface");
                for i in &interfaces {
                    let snapshot = i.clone();
                    let table = b.msg_open_table("");
                    b.msg_string("interface", &snapshot.name);
                    snapshot.dump_status_with(&mut b, 60, &snapshot.proto_ip.prefixes);
                    b.msg_close(table);
                }
                b.msg_close(arr);
                black_box(b.payload());
            },
        );
        profile_support::measure(
            &format!("interface_dump_borrowed_{count}"),
            n,
            &filter,
            || {
                let mut b = BlobBuf::with_capacity(1024);
                let arr = b.msg_open_array("interface");
                for i in &interfaces {
                    let table = b.msg_open_table("");
                    b.msg_string("interface", &i.name);
                    i.dump_status_with(&mut b, 60, &i.proto_ip.prefixes);
                    b.msg_close(table);
                }
                b.msg_close(arr);
                black_box(b.payload());
            },
        );
        for limit in [64 * 1024, 128 * 1024] {
            let mut b = BlobBuf::with_capacity(1024);
            profile_support::measure(
                &format!("interface_dump_reused_{count}_limit{limit}"),
                n,
                &filter,
                || {
                    let arr = b.msg_open_array("interface");
                    for i in &interfaces {
                        let table = b.msg_open_table("");
                        b.msg_string("interface", &i.name);
                        i.dump_status_with(&mut b, 60, &i.proto_ip.prefixes);
                        b.msg_close(table);
                    }
                    b.msg_close(arr);
                    black_box(b.payload());
                    b.reset_bounded(limit);
                },
            );
        }
    }
    let ethtool = ethtool::Ethtool::open().unwrap();
    let ioctl = sys::IfIoctl::open().unwrap();
    for present in [false, true] {
        let mut d = device::Device::new("lo", "Network device");
        d.present = present;
        d.active = present;
        d.link_active = present;
        if present {
            d.orig_settings = device::read_settings("lo", &ethtool, &ioctl);
            assert_eq!(
                ethtool::statistics("lo").len(),
                ethtool::STAT_COUNTERS.len()
            );
        }
        let label = if present {
            "device_status_lo"
        } else {
            "device_status_absent"
        };
        profile_support::measure(label, n, &filter, || {
            let mut b = BlobBuf::with_capacity(1024);
            d.dump_status(&mut b, Some(&ethtool), None);
            black_box(b.payload());
        });
        let mut b = BlobBuf::with_capacity(1024);
        d.dump_status(&mut b, Some(&ethtool), None);
        assert!(blob::fields(b.payload()).any(|f| f.name == "present"));
    }
    profile_support::measure("statistics_lo", n, &filter, || {
        black_box(ethtool::statistics(black_box("lo")));
    });
    profile_support::measure("one_sysfs_counter", n, &filter, || {
        black_box(dev_sysfs("lo", "statistics/rx_bytes").unwrap());
    });
}

// 98ac07f projection retained solely for the paired offline comparison.
fn prior_resolver(interfaces: &[interface::Interface]) -> String {
    use interface::{Interface, State};
    use std::net::IpAddr;
    /// `write_resolv_conf_entries`: nameserver lines, then search lines.
    fn write_resolv_entries(out: &mut String, ip: &interface::IpSettings, dev: &str) {
        for s in &ip.dns_servers {
            match s {
                IpAddr::V6(a) if (a.segments()[0] & 0xffc0) == 0xfe80 => {
                    out.push_str(&format!("nameserver {a}%{dev}\n"))
                }
                a => out.push_str(&format!("nameserver {a}\n")),
            }
        }
        for d in &ip.dns_search {
            out.push_str(&format!("search {d}\n"));
        }
    }

    let mut ifs: Vec<&Interface> = interfaces
        .iter()
        .filter(|i| {
            i.state == State::Up
                && !(i.config_ip.dns_servers.is_empty()
                    && i.config_ip.dns_search.is_empty()
                    && i.proto_ip.dns_servers.is_empty()
                    && i.proto_ip.dns_search.is_empty())
        })
        .collect();
    ifs.sort_by(|a, b| {
        a.dns_metric
            .cmp(&b.dns_metric)
            .then(a.metric.cmp(&b.metric))
            .then(a.name.cmp(&b.name))
    });
    let mut out = String::new();
    for i in ifs {
        let dev = i
            .l3_device
            .clone()
            .or_else(|| i.device.clone())
            .unwrap_or_default();
        out.push_str(&format!("# Interface {}\n", i.name));
        write_resolv_entries(&mut out, &i.config_ip, &dev);
        if !i.proto_ip.no_dns {
            write_resolv_entries(&mut out, &i.proto_ip, &dev);
        }
    }
    out
}

fn profile_resolver(n: u64) {
    let dir = std::env::temp_dir().join(format!("owrt-resolver-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("fixture");
    for count in [0, 1, 2, 8, 32] {
        let ifs = (0..count)
            .map(|j| {
                let mut i = interface(j);
                i.dns_metric = (count - j) as u32 % 3;
                i.proto_ip.dns_servers =
                    vec!["192.0.2.1".parse().unwrap(), "fe80::1".parse().unwrap()];
                i.config_ip.dns_search = vec!["example.test".into()];
                i
            })
            .collect::<Vec<_>>();
        let expected = prior_resolver(&ifs);
        assert_eq!(resolver::render(&ifs), expected);
        std::fs::write(&path, expected).unwrap();
        for round in 0..8 {
            let order = if round % 2 == 0 { "ABBA" } else { "BAAB" };
            for phase in ["AA", "AB"] {
                for (pos, arm) in order.bytes().enumerate() {
                    let label = format!("resolver-{count}-{round}-{phase}-{pos}");
                    if phase == "AA" || arm == b'A' {
                        profile_support::measure(&label, n, "", || {
                            let text = prior_resolver(black_box(&ifs));
                            assert!(std::fs::read(&path).unwrap() == text.as_bytes());
                        });
                    } else {
                        profile_support::measure(&label, n, "", || {
                            let text = resolver::render(black_box(&ifs));
                            assert!(resolver::identical(
                                std::fs::File::open(&path).unwrap(),
                                text.as_bytes()
                            )
                            .unwrap());
                        });
                    }
                }
            }
        }
    }
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

fn oracle_resolver() {
    // The projected C printer sees the same addresses, in the same list order.
    let mut i = interface(0);
    i.config_ip.dns_search = vec!["a.test".into()];
    for addr in ["192.0.2.1", "fe7f::1", "fe80::2", "febf::3", "fec0::4"] {
        i.config_ip.dns_servers.push(addr.parse().unwrap());
    }
    print!("{}", resolver::render(&[i]));
}
