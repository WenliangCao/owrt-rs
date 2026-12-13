//! The only OS boundary of the callback interpreter. Nothing here is run
//! on a protocol client's behalf by the daemon's event loop.

use super::{dynamic::Plugin, v6::Knob, Call, Device, Effects, Env, Family, Plan};
use owrt_ubus::{BlobBuf, Connection};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const STOCK: &str = "/etc/owrt-dhcp-stock";
const TIMEOUT: Duration = Duration::from_secs(30);

impl Family {
    fn hook(self) -> (&'static str, &'static [u8]) {
        match self {
            Self::Four => (
                "/etc/udhcpc.user",
                b"# This script is sourced by udhcpc's dhcp.script at every DHCP event.\n",
            ),
            Self::Six => (
                "/etc/odhcp6c.user",
                b"# This script is sourced by odhcp6c's dhcpv6.script at every DHCPv6 event.\n",
            ),
        }
    }
}

/// A hook can observe shell-local state and override the exit status. Only
/// admit an absent, empty, or byte-exact inert package stub and no visible
/// fragments. Treat I/O uncertainty as a request for the original script.
fn inert(path: &str, stub: &[u8]) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= stub.len() as u64 => {
            let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
            let mut file = OpenOptions::new()
                .read(true)
                .custom_flags(flags.bits() as i32)
                .open(path)?;
            const LIMIT: usize = 128;
            let mut data = [0; LIMIT];
            let mut rest = &mut data[..];
            while !rest.is_empty() {
                let read = file.read(rest)?;
                if read == 0 {
                    break;
                }
                rest = &mut rest[read..];
            }
            let len = LIMIT - rest.len();
            if len != 0 && &data[..len] != stub {
                return Ok(false);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        _ => return Ok(false),
    }
    let dir = format!("{path}.d");
    match fs::read_dir(dir) {
        Ok(entries) => {
            for item in entries {
                if !item?.file_name().as_encoded_bytes().starts_with(b".") {
                    return Ok(false);
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    Ok(true)
}

fn stock(family: Family) -> i32 {
    // The opt-in shebang is a comment to sh. Exec, don't spawn: the stock
    // transaction keeps $0, the original argument bytes, environment and PID.
    let _ = Command::new("/bin/sh")
        .arg(family.script())
        .args(std::env::args_os().skip(3))
        .exec();
    let _ = writeln!(io::stderr(), "netifd: cannot exec DHCP script");
    1
}

pub(crate) fn run() -> i32 {
    let mut args = std::env::args_os().skip(2);
    let Some(family) = args.next().as_deref().and_then(Family::from_path) else {
        return 2;
    };
    let dev = (family == Family::Six).then(|| args.next().unwrap_or_default());
    let action = args.next().unwrap_or_default();
    if action.is_empty() {
        let client = match family {
            Family::Four => "udhcpc",
            // Deliberate: matches the release diagnostic.
            Family::Six => "odhcpc6c",
        };
        let _ = writeln!(io::stdout(), "Error: should be run by {client}");
        return 1;
    }
    let device = if let Some(name) = dev.as_ref() {
        let Some(device) = name.to_str().and_then(Device::parse) else {
            let _ = writeln!(io::stderr(), "netifd: invalid DHCP device");
            return 1;
        };
        Some(device)
    } else {
        None
    };
    let (hook, stub) = family.hook();
    if !fs::symlink_metadata(STOCK).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        || !inert(hook, stub).unwrap_or(false)
    {
        return stock(family);
    }
    let Some(env) = Env::admit(std::env::vars_os()) else {
        return stock(family);
    };
    let Some(plan) = action.to_str().and_then(|a| Plan::prepare(device, a, &env)) else {
        return stock(family);
    };
    plan.commit(&mut System);
    0
}

struct System;

fn send(call: Call, message: BlobBuf) -> io::Result<i32> {
    // As with separate ubus CLI calls, each publication gets a fresh
    // transport. Never retry an ambiguous invocation on the next one.
    let (path, method) = call.target();
    let deadline = Instant::now() + TIMEOUT;
    let mut conn = Connection::connect(None)?;
    let id = conn.lookup_id_until(path, deadline)?;
    conn.invoke_status_until(id, method, message.payload(), deadline)
}

fn sysctl(device: Device<'_>, knob: Knob) -> String {
    let (kind, leaf) = knob.path();
    format!("/proc/sys/net/ipv6/{kind}/{}/{leaf}", device.0)
}

impl Effects for System {
    fn publish(&mut self, call: Call, message: BlobBuf) {
        if !matches!(send(call, message), Ok(0)) {
            let _ = writeln!(io::stderr(), "netifd: DHCP publication failed");
        }
    }

    fn hop_limit(&mut self, device: Device<'_>) -> Option<u32> {
        fs::read_to_string(sysctl(device, Knob::HopLimit))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    fn write(&mut self, device: Device<'_>, knob: Knob, value: u32) {
        // procfs expects a single complete value in one write.
        let line = format!("{value}\n");
        let result = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(sysctl(device, knob))
            .and_then(|mut file| file.write(line.as_bytes()));
        if !matches!(result, Ok(n) if n == line.len()) && knob != Knob::Mtu {
            let _ = writeln!(io::stderr(), "netifd: DHCP ND setting failed");
        }
    }

    fn available(&mut self, plugin: Plugin) -> bool {
        Path::new(plugin.path()).is_file()
    }

    fn zone(&mut self, interface: &str) -> String {
        let Ok(mut child) = Command::new("/sbin/fw3")
            .args(["-q", "network", interface])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return String::new();
        };
        match read_zone(&mut child) {
            Some(zone) => zone,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                String::new()
            }
        }
    }

    fn deprecated(&mut self) {
        let _ = writeln!(
            io::stdout(),
            "Environment variable 'timesvr' will be deprecated; use 'timesrv' instead."
        );
    }
}

/// fw3 may contend with a firewall reload. A failed, oversized or stalled
/// lookup loses just the inferred zone, never replays the link notification.
fn read_zone(child: &mut Child) -> Option<String> {
    use rustix::event::{poll, PollFd, PollFlags, Timespec};

    let deadline = Instant::now() + TIMEOUT;
    let mut stdout = child.stdout.take()?;
    let mut bytes = [0; 1024];
    let mut len = 0;
    loop {
        let mut fds = [PollFd::new(&stdout, PollFlags::IN)];
        let timeout = Timespec::try_from(deadline.checked_duration_since(Instant::now())?).ok()?;
        if poll(&mut fds, Some(&timeout)).ok()? == 0 {
            return None;
        }
        let n = stdout.read(&mut bytes[len..]).ok()?;
        if n == 0 {
            break;
        }
        len += n;
        if len == bytes.len() {
            return None;
        }
    }
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let text = std::str::from_utf8(&bytes[..len]).ok()?;
    Some(text.trim_end_matches('\n').to_owned())
}
