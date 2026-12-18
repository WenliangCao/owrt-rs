//! Paired dry runs against the actual installed ucode executable. Only
//! for a marked, no-disk AArch64 guest with a fake sysfs. The child names
//! are deliberately visible to both scanners via Linux's own procfs.

#![forbid(unsafe_code)]

#[path = "../src/steering/affinity.rs"]
mod affinity;

use owrt_ubus::json;
use rustix::{
    process::Pid,
    thread::{sched_getaffinity, set_name},
};
use std::ffi::CString;
use std::fs;
use std::io::{self, Error};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Child, Command, ExitCode};
use std::time::{Duration, Instant};

const OLD: &str = "/usr/libexec/network/packet-steering.uc";
const NEW: &str = "/candidate/packet-steering.uc";
const NET: &str = "/sys/class/net";

fn check(condition: bool, what: &str) -> io::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(Error::other(what.to_owned()))
    }
}

fn guard() -> io::Result<()> {
    check(
        std::env::consts::ARCH == "aarch64"
            && fs::read("/etc/disposable-integration")? == b"ram\n"
            && fs::read_to_string("/proc/cmdline")?
                .split_ascii_whitespace()
                .any(|s| s == "owrt_trial=1")
            && fs::read("/sys/.steering-fixture")? == b"synthetic\n"
            && !Path::new("/sys/kernel").exists(),
        "not the disposable fixture",
    )?;
    Ok(())
}

fn net(name: &str, chip: &str, phy: Option<u8>, queues: u8) -> io::Result<()> {
    let path = Path::new(NET).join(name);
    let dev = Path::new("/sys/devices").join(chip);
    fs::create_dir_all(&dev)?;
    fs::create_dir_all(&path)?;
    symlink(dev, path.join("device"))?;
    if let Some(id) = phy {
        fs::create_dir(path.join("phy80211"))?;
        fs::write(path.join("phy80211/index"), format!("{id}\n"))?;
    }
    for n in 0..queues {
        let q = path.join(format!("queues/rx-{n}"));
        fs::create_dir_all(&q)?;
        if !(name == "eth10" && n == 1) {
            fs::write(q.join("rps_cpus"), "unchanged")?;
        }
        fs::write(q.join("rps_flow_cnt"), "unchanged")?;
    }
    Ok(())
}

fn topology() -> io::Result<()> {
    fs::create_dir(NET)?;
    net("eth0", "shared", None, 4)?;
    net("eth1", "shared", None, 2)?;
    symlink("/sys/drivers/mtk_soc_eth", "/sys/devices/shared/driver")?;
    net("eth9", "single", None, 1)?;
    net("eth10", "no-worker", None, 2)?;
    net("ignored", "stack", None, 1)?;
    symlink("/sys/class/net/eth1", "/sys/class/net/ignored/lower_eth1")?;
    net("ap0", "radio0", Some(0), 2)?;
    net("ap1", "radio1", Some(1), 1)?;
    net("ap2", "radio1", Some(1), 3)?;
    fs::create_dir("/sys/class/net/virtual")?;
    Ok(())
}

fn cpu_topology(count: usize, paired: bool) -> io::Result<()> {
    for i in 0..count {
        let dir = format!("/sys/bus/cpu/devices/cpu{i}/topology");
        fs::create_dir_all(&dir)?;
        let core = if paired { i / 2 } else { i };
        fs::write(format!("{dir}/core_id"), format!("{core}\n"))?;
    }
    Ok(())
}

fn child(name: &str) -> io::Result<Child> {
    let child = Command::new(std::env::current_exe()?)
        .args(["name", name])
        .spawn()?;
    // Wait for Z rather than sleeping or calling try_wait(), which would
    // reap the task. This gives both scanners a real ENOENT on exe.
    let path = format!("/proc/{}/status", child.id());
    let start = Instant::now();
    loop {
        if fs::read_to_string(&path)?
            .lines()
            .any(|s| s.starts_with("State:\tZ"))
        {
            break;
        }
        check(
            start.elapsed() < Duration::from_secs(8),
            "timeout waiting for task",
        )?;
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(child)
}

fn affinity() -> io::Result<()> {
    // Change only this fixture's own PID and restore its initial CPU set.
    let me = std::process::id() as i32;
    let initial = sched_getaffinity(None)?;
    check(
        initial.count() == 2 && initial.is_set(0) && initial.is_set(1),
        "need a two-CPU guest",
    )?;
    for (list, bits) in [("1", 2), ("0", 1), ("0,1", 3)] {
        let ctl = Command::new("/usr/bin/taskset")
            .args(["-p", "-c", list, &me.to_string()])
            .output()?;
        check(ctl.status.success(), "original taskset failed")?;
        let expected = sched_getaffinity(None)?;
        rustix::thread::sched_setaffinity(None, &initial)?;
        affinity::bind(me, bits)?;
        let actual = sched_getaffinity(Pid::from_raw(me))?;
        check(
            actual == expected && actual.count() == u64::count_ones(bits),
            "affinity differs",
        )?;
    }
    check(sched_getaffinity(None)? == initial, "CPU set not restored")?;
    Ok(())
}

fn query(tool: &str, mode: &str, flows: &str) -> io::Result<(String, json::Json, json::Json)> {
    let out = Command::new(tool)
        .args(["-n", "-d", "-d", "-l", flows, mode])
        .output()?;
    check(
        out.status.success() && out.stdout.is_empty(),
        "dry run failed",
    )?;
    let log = String::from_utf8(out.stderr).map_err(Error::other)?;
    if log.is_empty() {
        return Ok((log, json::Json::Null, json::Json::Null));
    }
    let (ops, tail) = log
        .split_once("devices: ")
        .ok_or_else(|| Error::other("missing groups"))?;
    let (devices, cpus) = tail
        .split_once("cpus: ")
        .ok_or_else(|| Error::other("missing CPU state"))?;
    let parse = |s: &str| {
        json::parse_unique(s.as_bytes()).map_err(|_| Error::other("invalid debug object"))
    };
    Ok((ops.into(), parse(devices)?, parse(cpus)?))
}

fn run() -> io::Result<()> {
    guard()?;
    if let Some(name) = std::env::args().nth(2) {
        set_name(&CString::new(name)?)?;
        return Ok(());
    }
    check(
        Path::new(OLD).is_file() && Path::new(NEW).is_file(),
        "missing fixtures",
    )?;
    topology()?;
    affinity()?;
    let children = [
        "napi/mtk_eth-0",
        "napi/mtk_eth-1",
        "napi/mtk_eth-2",
        "napi/mtk_eth-3",
        "napi/eth9-0",
        "mt76-tx phy1",
        "napi/phy1-0",
        "napi/phy1-1",
        "napi/phy0-1",
        "napi/phy0-2",
        "napi/phy0-3",
        "napi/ignored-1",
    ]
    .map(child);
    let mut children = children.into_iter().collect::<io::Result<Vec<_>>>()?;
    let mut count = 0;
    let mut events = 0;
    for n in [1, 2, 3, 4, 6, 8] {
        for paired in [false, true] {
            cpu_topology(n, paired)?;
            for (mode, flows) in [("", "0"), ("0", "107"), ("1", "1024"), ("2", "65535")] {
                let (ops, devices, cpus) = query(OLD, mode, flows)?;
                let (new_ops, new_devices, new_cpus) = query(NEW, mode, flows)?;
                if ops != new_ops || devices != new_devices || cpus != new_cpus {
                    eprintln!(
                        "different: cores={n}, paired={paired}, mode={mode}, operations={} groups={} CPU={}",
                        ops != new_ops,
                        devices != new_devices,
                        cpus != new_cpus
                    );
                    eprintln!(
                        "old={ops}{devices:?}{cpus:?}\nnew={new_ops}{new_devices:?}{new_cpus:?}"
                    );
                    return Err(Error::other("different plan"));
                }
                check(
                    (n == 1 && ops.is_empty())
                        || (ops.contains("napi/eth9-0")
                            && ops.contains("mt76-tx phy1")
                            && !ops.contains("ignored")
                            && !ops.contains("napi/mtk_eth-0")),
                    "missing or unexpected worker",
                )?;
                count += 1;
                events += ops.lines().count();
            }
        }
    }
    for child in &mut children {
        check(child.wait()?.success(), "fixture child failed")?;
    }
    check(
        fs::read("/sys/class/net/eth0/queues/rx-0/rps_cpus")? == b"unchanged",
        "dry run wrote a queue",
    )?;
    println!("steering: {count} paired plans; {events} ordered actions; 3 live self-affinities");
    Ok(())
}

fn main() -> ExitCode {
    if let Err(e) = run() {
        eprintln!("steering trial: {e}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
