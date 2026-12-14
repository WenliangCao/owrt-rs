//! C5 transcript for a no-NIC, no-drive ARM64 RAM guest only. One binary
//! supplies deterministic external applets and calls the real ubus object.
//! Do not install it, start it on a router, or replace any host programs.
#![forbid(unsafe_code)]
use owrt_ubus::{convert, json, Connection};
use std::env;
use std::fs;
use std::io::{self, Error, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;
use std::process::ExitCode;

const TOOLS: &[&str] = &[
    "/sbin/block",
    "/bin/date",
    "/etc/init.d/sysfixtime",
    "/etc/init.d/atlas-probe",
    "/usr/bin/luci-bwc",
    "/sbin/swconfig",
    "/usr/sbin/conntrack",
];
const FSTAB: &str = "/etc/config/fstab";
const EVENTS: &str = "/tmp/luci-fixture/events";
const MODE: &str = "/tmp/luci-fixture/mode";

fn require(ok: bool) -> io::Result<()> {
    ok.then_some(())
        .ok_or_else(|| Error::other("not the RAM fixture"))
}

fn guest() -> io::Result<()> {
    require(
        fs::read("/etc/disposable-integration")? == b"ram\n"
            && fs::read_to_string("/proc/cmdline")?
                .split_ascii_whitespace()
                .any(|v| v == "owrt_trial=1")
            && fs::read_to_string("/proc/sys/kernel/hostname")?.trim() == "Atlas",
    )?;
    for entry in fs::read_dir("/sys/class/net")? {
        require(entry?.file_name() == "lo")?;
    }
    Ok(())
}

fn applet(name: &str) -> io::Result<ExitCode> {
    let args: Vec<_> = env::args().skip(1).collect();
    let mut events = fs::OpenOptions::new().append(true).open(EVENTS)?;
    writeln!(events, "{name} {args:?}")?;
    match name {
        "atlas-probe" => {
            require(env::vars_os().next().is_none())?;
            if args.first().is_some_and(|a| a == "reload") {
                return Ok(ExitCode::FAILURE);
            }
        }
        "date" => return Ok(ExitCode::FAILURE), // sysfixtime must still follow
        "sysfixtime" => {}
        "luci-bwc" => println!("[10,1],[20,3]"),
        "swconfig" if args.last().is_some_and(|a| a == "help") => {
            if args.get(1).is_some_and(|v| v == "switch7") {
                println!("switch7: sw_1(Atlas) cpu @ 1, vlans: 16+");
                println!("  --vlan\n  Attribute: vid\n  --port\n  Attribute: pvid");
            } else {
                println!("switch0: eth0 (Atlas), ports: 2 (cpu @ 1), vlans: 8");
            }
        }
        "swconfig" => println!("Port 0:\n\tlink: port:0 link:up speed:1000baseT full-duplex\nlink: 10 Mbps\nVLAN label:\nPort 1: link: 77Mb\nPort 2: status: up 2500 Mbps\nVLAN 3:\nPort 3:"),
        "conntrack" => {
            println!("ipv4 2 tcp 6 27 ESTABLISHED src=192.0.2.2 dst=192.0.2.3 sport=55 dport=60")
        }
        "block" if args.first().is_some_and(|a| a == "info") => {
            println!(r#"/dev/ramfixture: UUID="1234" TYPE="ext4""#);
        }
        "block" => match fs::read_to_string(MODE)?.as_str() {
            "partial" => {
                print!("partial");
                return Ok(ExitCode::FAILURE);
            }
            "empty" => {}
            "success" => println!("config global"),
            _ => return Err(Error::other("unknown fixture")),
        },
        _ => return Err(Error::other("unknown applet")),
    }
    Ok(ExitCode::SUCCESS)
}

fn probe() -> io::Result<()> {
    let own = fs::metadata("/native/luci-exec")?;
    for path in TOOLS {
        let file = fs::symlink_metadata(path)?;
        require(file.is_file() && (own.dev(), own.ino()) == (file.dev(), file.ino()))?;
    }
    require(fs::read(FSTAB)? == b"synthetic-before\n")?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create("/tmp/luci-fixture")?;
    fs::File::create_new(EVENTS)?;
    let mut bus = Connection::connect(None)?;
    let id = bus.lookup_id("luci", 5000)?;
    let mut call = |method: &str, args: &str| -> io::Result<()> {
        let args = json::parse(args).map_err(Error::other)?;
        let reply = bus.invoke_status(id, method, &convert::object_to_payload(&args), 20000)?;
        let data = convert::fields_to_json(&reply.fields_view()).map_err(Error::other)?;
        println!("RPC {method} {} {}", reply.status, data.to_compact());
        Ok(())
    };
    for name in [
        "getVersion",
        "getUnixtime",
        "getTimezones",
        "getLEDs",
        "getUSBDevices",
        "getConntrackHelpers",
        "getFeatures",
        "getBlockDevices",
        "getMountPoints",
        "getConntrackList",
        "getProcessList",
        "getBuiltinEthernetPorts",
        "getOdhcp6cStats",
    ] {
        call(name, "{}")?;
    }
    for (method, args) in [
        ("getInitList", r#"{"name":"atlas-probe"}"#),
        ("getInitList", r#"{"name":"absent-probe"}"#),
        (
            "setInitAction",
            r#"{"name":"absent-probe","action":"start"}"#,
        ),
        (
            "setInitAction",
            r#"{"name":"atlas-probe","action":"invalid"}"#,
        ),
        (
            "setInitAction",
            r#"{"name":"nested/atlas-probe","action":"start"}"#,
        ),
        (
            "setInitAction",
            r#"{"name":"atlas-probe","action":"reload"}"#,
        ),
        ("setLocaltime", r#"{"localtime":1700000000}"#),
        ("setLocaltime", r#"{"localtime":"invalid"}"#),
        ("setPassword", r#"{"username":42}"#), // type validation only
        ("getSwconfigFeatures", r#"{"switch":"atlas guest's $name"}"#),
        ("getSwconfigFeatures", r#"{"switch":"switch7"}"#),
        ("getSwconfigPortState", "{}"),
        ("getRealtimeStats", "{}"),
        ("getRealtimeStats", r#"{"mode":"load"}"#),
        ("getRealtimeStats", r#"{"mode":"conntrack"}"#),
        ("getRealtimeStats", r#"{"mode":"interface"}"#),
        (
            "getRealtimeStats",
            r#"{"mode":"wireless","device":"atlas guest's $name"}"#,
        ),
        (
            "getRealtimeStats",
            r#"{"mode":"interface","device":"μ wifi"}"#,
        ),
        ("getRealtimeStats", r#"{"unknown":true}"#),
    ] {
        call(method, args)?;
    }
    for outcome in ["partial", "empty", "success"] {
        fs::write(MODE, outcome)?;
        call("setBlockDetect", "{}")?;
        println!("FSTAB {outcome} {:?}", fs::read_to_string(FSTAB)?);
    }
    for line in fs::read_to_string(EVENTS)?.lines() {
        println!("EVENT {line}");
    }
    Ok(())
}

fn main() -> io::Result<ExitCode> {
    guest()?;
    let path = env::args()
        .next()
        .ok_or_else(|| Error::other("missing program name"))?;
    if path == "/native/luci-exec" {
        probe()?;
        Ok(ExitCode::SUCCESS)
    } else {
        applet(
            Path::new(&path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default(),
        )
    }
}
