//! Test peer for a disposable ARM64 guest without a NIC or host filesystem.
//! It owns no real interface and implements no network configuration.
//! Only known fixture values are accepted; never execute commands from ubus.
#![forbid(unsafe_code)]
use owrt_ubus::{BlobBuf, Connection, Incoming, Request, blob, status};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const SOCKET: &str = "/var/containers/ubus-vm/ubus.sock";
fn field<'a>(data: &'a [u8], name: &str) -> blob::Field<'a> {
    blob::fields(data)
        .find(|row| row.name == name)
        .expect("missing fixture field")
}
fn receive(bus: &mut Connection, object: u32, method: &str) -> io::Result<Request> {
    let end = Instant::now() + Duration::from_secs(8);
    while Instant::now() < end {
        if let Some(Incoming::Invoke(request)) = bus.next_incoming(500)? {
            assert_eq!(request.objid, object);
            assert_eq!(request.method, method);
            println!("observed {method}");
            return Ok(request);
        }
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, method.to_owned()))
}
fn net(bus: &mut Connection, id: u32, start: bool) -> io::Result<u64> {
    let mut request = receive(bus, id, "netns_updown")?;
    assert_eq!(field(&request.data, "start").as_bool(), Some(start));
    if start {
        assert_eq!(field(&request.data, "jail").as_str(), Some("vm"));
    }
    let supplied = File::from(request.fd.take().expect("missing netns descriptor")).metadata()?;
    let own = fs::metadata("/proc/self/ns/net")?;
    assert_eq!(own.dev(), supplied.dev());
    assert_eq!(own.ino() != supplied.ino(), start);
    bus.reply_status(&request, status::OK, None)?;
    Ok(supplied.ino())
}
fn command<'a>(request: &'a Request, name: &str) -> blob::Field<'a> {
    assert_eq!(field(&request.data, "name").as_str(), Some("vm"));
    field(field(&request.data, "instances").data, name)
}
fn main() -> io::Result<()> {
    assert_eq!(fs::read("/etc/ujail-guest")?, b"DISPOSABLE\n");
    assert_eq!(
        fs::read_link("/proc/1/exe")?.file_name().unwrap(),
        "busybox"
    );
    let mut host = Connection::connect(None)?;
    let service = host.add_object("service", &[], 3000)?;
    let network = host.add_object("network", &[("netns_updown", &[])], 3000)?;
    let container = host.add_object(
        "container",
        &[("console_set", &[]), ("add", &[]), ("delete", &[])],
        3000,
    )?;
    fs::write("/tmp/peer-ready", "ready")?;
    let mut console = receive(&mut host, container, "console_set")?;
    assert_eq!(field(&console.data, "name").as_str(), Some("vm"));
    let mut master = File::from(console.fd.take().expect("missing PTY"));
    assert!(rustix::termios::isatty(&master));
    host.reply_status(&console, status::OK, None)?;
    let newns = net(&mut host, network, true)?;
    let start = receive(&mut host, container, "add")?;
    let ubus = command(&start, "ubus");
    let cmd = field(ubus.data, "command")
        .children()
        .map(|f| f.as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(cmd, ["/sbin/ubusd", "-s", SOCKET]);
    let mut guest_process = Command::new("/sbin/ubusd").args(["-s", SOCKET]).spawn()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while !Path::new(SOCKET).exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut guest = Connection::connect_timeout(Some(SOCKET), Duration::from_secs(2))?;
    let inside = guest.add_object("network", &[("reload", &[]), ("netns_updown", &[])], 3000)?;
    host.reply_status(&start, status::OK, None)?;
    let netifd = receive(&mut host, container, "add")?;
    let instance = command(&netifd, "netifd");
    let jail = field(instance.data, "jail");
    let ns = field(jail.data, "setns").children().next().unwrap();
    let pid = field(ns.data, "pid").as_u32().expect("missing pid");
    assert_eq!(fs::metadata(format!("/proc/{pid}/ns/net"))?.ino(), newns);
    assert_eq!(
        field(ns.data, "namespaces")
            .children()
            .map(|f| f.as_str().unwrap())
            .collect::<Vec<_>>(),
        ["net", "ipc", "uts"]
    );
    for key in ["log", "procfs", "sysfs", "requirejail"] {
        assert_eq!(field(jail.data, key).as_bool(), Some(true));
    }
    let cfg = field(jail.data, "mount")
        .children()
        .find_map(|f| f.name.strip_suffix(":/etc/config"))
        .unwrap();
    assert!(cfg.starts_with("/var/containers/ujail-uci-"));
    let path = Path::new(cfg).join("network");
    let first = fs::metadata(&path)?.ino();
    let text = fs::read_to_string(&path)?;
    assert!(
        text.contains("loopback")
            && text.contains("host_device")
            && text.contains("vm-vlink")
            && !text.contains("unrelated")
    );
    host.reply_status(&netifd, status::OK, None)?;
    let mut fds = [PollFd::new(&master, PollFlags::IN)];
    poll(
        &mut fds,
        Some(&Timespec {
            tv_sec: 4,
            tv_nsec: 0,
        }),
    )?;
    assert!(fds[0].revents().contains(PollFlags::IN));
    let mut buf = [0; 200];
    let len = master.read(&mut buf)?;
    assert!(
        buf[..len].starts_with(b"network-ready"),
        "{:?}",
        String::from_utf8_lossy(&buf[..len])
    );
    let mut b = BlobBuf::new();
    b.msg_string("config", "network");
    host.notify(service, "config.change", b.payload())?;
    let reload = receive(&mut guest, inside, "reload")?;
    assert_ne!(first, fs::metadata(&path)?.ino());
    assert_eq!(text, fs::read_to_string(&path)?);
    guest.reply_status(&reload, status::OK, None)?;
    master.write_all(b"done\n")?;
    net(&mut guest, inside, false)?;
    for name in ["netifd", "ubus"] {
        let delete = receive(&mut host, container, "delete")?;
        assert_eq!(field(&delete.data, "instance").as_str(), Some(name));
        if name == "ubus" {
            guest_process.kill()?;
            guest_process.wait()?;
            fs::remove_file(SOCKET)?;
        }
        host.reply_status(&delete, status::OK, None)?;
    }
    println!("PEER_DONE");
    Ok(())
}
