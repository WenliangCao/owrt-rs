#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use rustix::process::{kill_process, Pid, Signal};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn run_exits_promptly_on_sigterm() {
    let target = "127.0.0.1:9,127.0.0.1:9,127.0.0.1:9,127.0.0.1:9";
    let mut child = Command::new(env!("CARGO_BIN_EXE_warp-failover"))
        .arg("run")
        .env("WARP_FAILOVER_TARGETS", target)
        .env("WARP_FAILOVER_TIMEOUT_MS", "50")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let pid = Pid::from_raw(child.id() as i32).unwrap();
    kill_process(pid, Signal::TERM).unwrap();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() >= Duration::from_millis(200) {
            let _ = kill_process(pid, Signal::KILL);
            let _ = child.wait();
            panic!("warp-failover did not exit within 200ms of SIGTERM");
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(
        status.success(),
        "warp-failover exited with unexpected status {status}"
    );
}
