//! PID 1 only in the diskless system lab. Run through owrt-tools rom-lab.
//! Execute independent original and candidate processes, not their inner functions.

#![forbid(unsafe_code)]

use owrt_ubus::json::{self, Json};
use std::fs;
use std::io::{self, Error};
use std::net::Ipv4Addr;
use std::os::unix::{fs::symlink, process::CommandExt};
use std::process::{self, Command, Output, Stdio};
use std::time::Duration;

const APP: &str = "/usr/libexec/system-rs";
const CALC: &str = "/bin/ipcalc.sh";
const DHCP: &str = "/lib/netifd/dhcp-get-server.sh";
const IFSTATUS: &str = "/sbin/ifstatus";
const DEVSTATUS: &str = "/sbin/devstatus";
const UP: &str = "/sbin/ifup";
const DOWN: &str = "/sbin/ifdown";

fn cmd(name: &str) -> Command {
    let mut command = Command::new(name);
    command
        .env_clear()
        .env("PATH", "/bin:/sbin:/usr/bin:/usr/sbin")
        .stdin(Stdio::null());
    command
}

fn ok(name: &str, args: &[&str]) -> io::Result<Vec<u8>> {
    let result = cmd(name).args(args).output()?;
    if !result.status.success() {
        return Err(Error::other(format!("{name} {args:?}: {}", result.status)));
    }
    Ok(result.stdout)
}

fn prepare() -> io::Result<()> {
    for fs in ["proc", "sysfs"] {
        ok(
            "/bin/mount",
            &["-t", fs, fs, if fs == "proc" { "/proc" } else { "/sys" }],
        )?;
    }
    if !fs::read_to_string("/proc/cmdline")?
        .split_whitespace()
        .any(|x| x == "owrt_trial=1")
        || fs::read("/sys/firmware/devicetree/base/compatible")? != b"linux,dummy-virt\0"
        || !fs::read_dir("/sys/class/net")?.all(|e| e.is_ok_and(|e| e.file_name() == "lo"))
        || !fs::read_dir("/sys/block")?
            .all(|e| e.is_ok_and(|e| e.file_name().as_encoded_bytes().starts_with(b"loop")))
    {
        return Err(Error::other("not an isolated VM"));
    }
    for path in [
        "/var/run/ubus",
        "/tmp/initd",
        "/tmp/rcd",
        "/tmp/.uci",
        "/var/run/rpcd",
        "/var/lock",
        "/tmp/resolv.conf.d",
        "/var/log",
        "/var/state",
    ] {
        fs::create_dir_all(path)?;
    }
    fs::write(
        "/etc/config/network",
        "config interface 'loopback'\n option device 'lo'\n option proto 'static'\n option ipaddr '127.0.0.1'\n option netmask '255.0.0.0'\n list dns '192.0.2.2'\n",
    )?;
    fs::write(
        "/etc/config/system",
        "config system 'core'\n option hostname 'Atlas'\n option timezone 'GMT0'\n",
    )?;
    fs::write("/proc/sys/kernel/hostname", "Atlas")?;
    fs::write(
        "/etc/config/firewall",
        "config defaults\n option input 'ACCEPT'\n option output 'ACCEPT'\n option forward 'REJECT'\n",
    )?;
    for cfg in ["/etc/config/wireless", "/etc/config/dhcp"] {
        fs::write(cfg, b"")?;
    }
    fs::write("/etc/board.json", b"{}\n")
}

fn observe(expected: bool) -> io::Result<()> {
    let state = ok(
        "/bin/ubus",
        &["call", "network.interface.loopback", "status"],
    )?;
    if json::parse_unique(&state).map_err(Error::other)?.get("up") != Some(&Json::Bool(expected)) {
        return Err(Error::other(format!(
            "loopback did not reach up={expected}"
        )));
    }
    Ok(())
}

fn readback(expected: bool) -> io::Result<()> {
    observe(expected)?;
    ok(
        "/bin/ubus",
        &[
            "call",
            "network.interface.loopback",
            if expected { "down" } else { "up" },
        ],
    )?;
    observe(!expected)
}

fn normalize_uptime(mut result: Output) -> Output {
    let key = b"\n\t\"uptime\": ";
    if let Some(position) = result.stdout.windows(key.len()).position(|v| v == key) {
        let start = position + key.len();
        let digits = result.stdout[start..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        result.stdout.drain(start..start + digits);
    }
    result
}

#[derive(Default)]
struct Cases {
    total: usize,
    reads: usize,
}

impl Cases {
    fn compare(&mut self, app: &str, args: &[&str], expected: Option<bool>) -> io::Result<()> {
        self.total += 1;
        let mut run = |path| -> io::Result<Output> {
            let result = cmd(path)
                .arg0(app)
                .args(args)
                .env("serverid", "192.0.2.1")
                .output()?;
            if let Some(up) = expected {
                readback(up)?;
                self.reads += 1;
            }
            Ok(if app == IFSTATUS {
                normalize_uptime(result)
            } else {
                result
            })
        };
        let old = run(app)?;
        let new = run(APP)?;
        if old.status.code().is_none()
            || old.status != new.status
            || old.stdout != new.stdout
            || old.stderr != new.stderr
        {
            return Err(Error::other(format!(
                "mismatch #{} {app} {args:?} {old:?} vs {new:?}",
                self.total
            )));
        }
        Ok(())
    }

    fn ip(&mut self, args: &[&str]) -> io::Result<()> {
        self.compare(CALC, args, None)
    }

    fn offline(&mut self) -> io::Result<()> {
        for bits in 0..=32 {
            let prefix = format!("192.0.2.3/{bits}");
            self.ip(&[&prefix, "1", "255"])?;
            for flag in ["-d", "-x"] {
                self.ip(&[flag, &prefix, "1", "255"])?;
            }
            let mask = Ipv4Addr::from(!u32::MAX.checked_shr(bits).unwrap_or(0)).to_string();
            self.ip(&["198.51.100.220", &mask])?;
            self.ip(&[&format!("0.0.0.0/{mask}"), "0", "4294967295"])?;
        }
        for arg in [
            "0",
            "0.0.0.0/0",
            "0.0.0.0/0/1",
            "2.3.4.5",
            "2.3.4.5/",
            "2.3.4.5/33",
            "2.3.4.5/01",
            "2.3.4.5/08",
            "2.3.4.5/0x10",
            "2.3.4.5/4294967296",
            "2.3.4.5/255.255.0.128",
            "123.003.4.5/8",
            "123.003.4.5/99",
            "123.255.256.4/8",
            "127.0.0.1/32",
            "255.255.255.255/32",
        ] {
            self.ip(&[arg])?;
        }
        for offset in ["0", "1", "2", "254", "255", "256", "4294967295"] {
            for length in ["0", "1", "2", "255", "4294967295"] {
                self.ip(&["10.0.0.1/24", offset, length])?;
            }
        }
        for pair in [
            &[][..],
            &["-x"],
            &["1.2.3.4/24", "", ""],
            &["1.2.3.4/24", "0"],
            &["1.2.3.4/24", "x", "1"],
            &["1.2.3.4/24", "1", "xx"],
            &["1.2.3.4/24", "1", "08"],
            &["0.0.0.0/31", "0", "0"],
            &["255.255.255.255/32", "0", "1"],
            &["1.2.3.4/24", "1", "2", "3"],
        ] {
            self.ip(pair)?;
        }
        for op in ["bound", "renew", "deconfig", ""] {
            self.compare(DHCP, &[op], None)?;
        }
        for (path, arg) in [
            (UP, "missing"),
            (DOWN, "missing"),
            (IFSTATUS, "lan"),
            (DEVSTATUS, "lo"),
            (DOWN, "-a"),
            (UP, "-a"),
        ] {
            self.compare(path, &[arg], None)?;
        }
        println!("trial: {} offline checks", self.total);
        Ok(())
    }

    fn online(&mut self) -> io::Result<()> {
        let mut children = Vec::new();
        children.push(cmd("/sbin/ubusd").spawn()?);
        std::thread::sleep(Duration::from_secs(1));
        children.push(cmd("/sbin/procd").args(["-I", "/tmp/initd"]).spawn()?);
        ok("/bin/ubus", &["-t", "10", "wait_for", "service"])?;
        children.push(cmd("/sbin/rpcd").spawn()?);
        children.push(cmd("/sbin/netifd").spawn()?);
        ok(
            "/bin/ubus",
            &[
                "-t",
                "10",
                "wait_for",
                "session",
                "uci",
                "network.interface.loopback",
            ],
        )?;
        observe(true)?;
        for (path, arg) in [
            (IFSTATUS, "loopback"),
            (IFSTATUS, "missing"),
            (DEVSTATUS, "lo"),
            (DEVSTATUS, "missing"),
            (DOWN, "missing"),
            (UP, "missing"),
            (IFSTATUS, "*"),
            (DOWN, "l*"),
            (IFSTATUS, ""),
            (DEVSTATUS, ""),
        ] {
            self.compare(path, &[arg], None)?;
        }
        for arg in ["loopback", "-a"] {
            self.compare(DOWN, &[arg], Some(false))?;
            self.compare(UP, &[arg], Some(true))?;
        }
        if children
            .iter_mut()
            .any(|child| !matches!(child.try_wait(), Ok(None)))
        {
            return Err(Error::other("daemon exited before trial end"));
        }
        println!(
            "trial: {} exact pairs, {} independent state changes and inverse controls",
            self.total, self.reads
        );
        Ok(())
    }
}

fn activated() -> io::Result<()> {
    // Replace the real paths only in this RAM image. Not an APK install.
    for path in [CALC, DHCP, IFSTATUS, DEVSTATUS, UP, DOWN] {
        symlink(APP, "/tmp/candidate")?;
        fs::rename("/tmp/candidate", path)?;
    }
    ok(UP, &["loopback"])?;
    observe(true)?;
    ok(IFSTATUS, &["loopback"])?;
    ok(DEVSTATUS, &["lo"])?;
    if !ok(CALC, &["192.0.2.1/24"])?.ends_with(b"COUNT=256\n")
        || cmd(DHCP)
            .arg("bound")
            .env("serverid", "192.0.2.1")
            .output()?
            .stdout
            != b"192.0.2.1\n"
    {
        return Err(Error::other("installed applet output"));
    }
    ok(DOWN, &["loopback"])?;
    observe(false)
}

fn main() -> io::Result<()> {
    if process::id() != 1 || fs::read("/etc/disposable-integration")? != b"ram\n" {
        return Err(Error::other("lab init only"));
    }
    prepare()?;
    let mut cases = Cases::default();
    match cases
        .offline()
        .and_then(|_| cases.online())
        .and_then(|_| activated())
    {
        Ok(()) => println!("trial: PASS"),
        Err(e) => println!("trial: FAIL {e}"),
    }
    Err(cmd("/sbin/poweroff").arg("-f").exec())
}
