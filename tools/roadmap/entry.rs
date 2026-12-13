//! Copied next to the product modules in a disposable crate by entry.py.
//! No bus, socket, drivers, hotplug commands or applied prefix assignments.
#![forbid(unsafe_code)]
use interface::{Address, Interface, State};
use owrt_netifd::{interface, ip};
use owrt_ubus::blob::{self, BlobBuf, MsgType};
use owrt_ubus::msg::status;
use std::net::{IpAddr, Ipv6Addr};
mod config;
mod logging;
mod process;
mod proto;
mod rt;

mod clock {
    pub fn now() -> u64 {
        100
    }
}
use clock::now;

mod sys {
    pub use owrt_netifd::sys::*;
    use std::io;
    #[derive(Default)]
    pub struct System {
        pub calls: Vec<String>,
        pub device: u32,
        pub fail: usize,
        pub writes: usize,
    }
    impl System {
        pub fn if_index(&mut self, dev: &str) -> io::Result<u32> {
            self.calls.push(format!("ifindex {dev} {}", self.device));
            Ok(self.device)
        }
        fn record(
            &mut self,
            action: &str,
            index: u32,
            arg: &impl std::fmt::Debug,
        ) -> io::Result<()> {
            self.writes += 1;
            let fail = self.writes == self.fail;
            self.calls.push(format!("{action} {index} {arg:?} {fail}"));
            if fail {
                Err(io::Error::other("fixture"))
            } else {
                Ok(())
            }
        }
        pub fn add_route(&mut self, i: u32, r: &Route) -> io::Result<()> {
            self.record("+r", i, r)
        }
        pub fn del_route(&mut self, i: u32, r: &Route) -> io::Result<()> {
            self.record("-r", i, r)
        }
        pub fn add_address(&mut self, i: u32, a: &Address) -> io::Result<()> {
            self.record("+a", i, a)
        }
        pub fn del_address(&mut self, i: u32, a: &Address) -> io::Result<()> {
            self.record("-a", i, a)
        }
        pub fn neighbor(&mut self, i: u32, n: &Neighbor, add: bool) -> io::Result<()> {
            self.record(if add { "+n" } else { "-n" }, i, n)
        }
    }
}

#[derive(Debug)]
enum Event {
    Up,
    Update,
}
struct Driver {
    interfaces: Vec<Interface>,
    cfg: config::Config,
    sys: sys::System,
    prefixes: Vec<ip::DevicePrefix>,
    resolvconf: String,
    proto: proto::ProtoState,
}
impl Driver {
    fn iface_claim(&mut self, _: &str, _: &str, _: bool) {
        self.sys.calls.push("claim".into());
    }
    fn emit_event(&mut self, _: &str, e: Event) {
        self.sys.calls.push(format!("{e:?}"));
    }
    fn proto_state(&mut self, _: &str) -> &mut proto::ProtoState {
        &mut self.proto
    }
    fn apply_config_routes(&mut self, _: &str, _: u32) {
        self.sys.calls.push("static".into());
    }
    fn apply_prefix_assignments(&mut self) {
        self.sys.calls.push("assign".into());
    }
    fn refresh_prefix_assignments(&mut self) {
        self.sys
            .calls
            .push(format!("PD {:?}", self.interfaces[0].proto_ip));
    }
}

include!("handlers.rs");

fn sample(step: usize, keep: bool) -> BlobBuf {
    let mut b = BlobBuf::new();
    b.msg_bool("keep", keep).msg_string("ifname", "fixture0");
    if step == 4 {
        return b;
    }
    b.msg_string("dns", "fe80::1")
        .msg_string("dns_search", "a.test");
    b.msg_string("ip6prefix", "2001:db8:1::/56,120,240");
    let a = b.msg_open_array("ipaddr");
    let c = b.msg_open_table("");
    b.msg_string("ipaddr", "192.0.2.3").msg_string("mask", "24");
    b.msg_close(c);
    b.msg_close(a);
    b.msg_string("gateway", if step == 2 { "bad" } else { "192.0.2.1" });
    let routes = b.msg_open_array("routes");
    for (dst, via) in [
        ("198.51.100.0/24", "192.0.2.4"),
        ("0.0.0.0/0", "192.0.2.2"),
        ("0.0.0.0/0", "192.0.2.1"),
        ("198.51.100.0/24", "192.0.2.5"),
    ] {
        let c = b.msg_open_table("");
        b.msg_string("target", dst).msg_string("gateway", via);
        b.msg_close(c);
    }
    b.msg_close(routes);
    let list = b.msg_open_array("neighbor");
    let neighbor = b.msg_open_table("");
    b.msg_string("ipaddr", "192.0.2.5");
    b.msg_close(neighbor);
    b.msg_close(list);
    b
}

fn trace(state: State, keep: bool, fail: usize, default: bool) {
    let mut i = Interface::new("wan");
    i.state = state;
    i.l3_device = Some("fixture0".into());
    let mut d = Driver {
        interfaces: vec![i],
        cfg: config::Config::default(),
        sys: sys::System {
            device: 7,
            ..Default::default()
        },
        prefixes: vec![],
        resolvconf: "fixture.resolv".into(),
        proto: proto::ProtoState::new(),
    };
    d.cfg.interfaces.push(config::InterfaceConfig {
        name: "wan".into(),
        device: Some("fixture0".into()),
        metric: 2,
        defaultroute: Some(default),
        ..Default::default()
    });
    for step in 0..5 {
        // Warm first, then fail one write in renewal, then invalid gateway,
        // new ifindex under the same name, and final withdrawal.
        d.sys.writes = 0;
        d.sys.fail = if step == 1 { fail } else { 0 };
        if step == 3 {
            d.sys.device = 8;
        }
        if step == 1 {
            std::fs::write(&d.resolvconf, b"stale").unwrap();
        }
        let msg = sample(step, keep && step < 4);
        let rc = d.apply_proto_link("wan", &blob::fields(msg.payload()).collect::<Vec<_>>());
        assert_eq!(rc, status::OK);
        let host = if step == 3 {
            Some(d.target_route("203.0.113.1".parse().unwrap(), false, None, None))
        } else {
            None
        };
        let text = std::fs::read_to_string(&d.resolvconf).unwrap();
        assert_ne!(text, "stale");
        let i = &d.interfaces[0];
        if step == 2 {
            assert!(i.errors.iter().any(|e| e.code == "INVALID_GATEWAY"));
        }
        println!(
            "{state:?} {keep} {default} {fail} {step} {rc} {host:?} {:?} {:?} {:?} {text:?}",
            d.sys.calls, d.interfaces, d.prefixes
        );
        d.sys.calls.clear();
    }
}

fn main() {
    for state in [State::Down, State::Setup, State::Up, State::Teardown] {
        for keep in [false, true] {
            for default in [true, false] {
                for fail in 0..=6 {
                    trace(state, keep, fail, default);
                }
            }
        }
    }
}
