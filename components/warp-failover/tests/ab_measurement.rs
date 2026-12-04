#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use owrt_warp_failover::config::Config;
use owrt_warp_failover::daemon::Daemon;
use owrt_warp_failover::net::NetControl;
use owrt_warp_failover::probe::NonblockingTcpProber;
use owrt_warp_failover::state::ForceOverride;
use owrt_warp_failover::syslog::Logger;
use std::cell::RefCell;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
use std::rc::Rc;
use std::time::{Duration, Instant};

struct MeasureNet {
    switched_at: Rc<RefCell<Option<Duration>>>,
    outage_start: Rc<RefCell<Instant>>,
}
impl NetControl for MeasureNet {
    fn tunnel_is_up(&self) -> bool {
        true
    }
    fn ensure_tunnel_up(&self) -> io::Result<()> {
        Ok(())
    }
    fn is_warp_active(&self) -> io::Result<bool> {
        Ok(false)
    }
    fn activate_warp(&self) -> io::Result<()> {
        *self.switched_at.borrow_mut() = Some(self.outage_start.borrow().elapsed());
        Ok(())
    }
    fn deactivate_warp(&self) -> io::Result<()> {
        Ok(())
    }
    fn cleanup(&self) -> io::Result<()> {
        Ok(())
    }
    fn wg_latest_handshakes(&self) -> io::Result<String> {
        Ok(String::new())
    }
}
struct NullLog;
impl Logger for NullLog {
    fn log(&mut self, _message: &str) {}
}

#[test]
#[ignore = "measurement benchmark; run explicitly with --nocapture"]
fn ab_fast_failover_measurement() {
    let open_a = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let open_b = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let open_a_addr = match open_a.local_addr().unwrap() {
        std::net::SocketAddr::V4(addr) => addr,
        std::net::SocketAddr::V6(_) => unreachable!(),
    };
    let open_b_addr = match open_b.local_addr().unwrap() {
        std::net::SocketAddr::V4(addr) => addr,
        std::net::SocketAddr::V6(_) => unreachable!(),
    };
    let targets = [
        open_a_addr,
        open_b_addr,
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 9),
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 8),
    ];
    let config = Config {
        targets: targets.to_vec(),
        bad_max_reachable: 1,
        ..Config::default()
    };
    let switched_at = Rc::new(RefCell::new(None));
    let outage_start = Rc::new(RefCell::new(Instant::now()));
    let mut daemon = Daemon::new(
        config,
        NonblockingTcpProber::new(),
        MeasureNet {
            switched_at: Rc::clone(&switched_at),
            outage_start: Rc::clone(&outage_start),
        },
        NullLog,
    );
    // Stabilize in the healthy native state with two open and two closed
    // targets. Dropping one listener is the outage: three targets are then
    // closed and only one remains reachable.
    let wait = daemon.step_once(ForceOverride::Auto).unwrap();
    assert_eq!(wait, daemon.config.normal_interval);
    assert!(switched_at.borrow().is_none());
    drop(open_b);
    *outage_start.borrow_mut() = Instant::now();
    let start = Instant::now();
    let mut rounds = 0;
    while switched_at.borrow().is_none() && start.elapsed() < Duration::from_secs(2) {
        let wait = daemon.step_once(ForceOverride::Auto).unwrap();
        rounds += 1;
        if switched_at.borrow().is_none() {
            std::thread::sleep(wait);
        }
    }
    let switched = switched_at.borrow().expect("switch did not happen");
    println!(
        "AB3 fast-failover 2open+2closed->1open+3closed: switch_after={:?} rounds={rounds} steady_state_forks=0 shell_baseline=30-40s/~70-forks-per-min",
        switched
    );
}
