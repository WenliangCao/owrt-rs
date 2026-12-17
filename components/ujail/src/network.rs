//! Host netifd/procd remain the authority for configuring links and starting
//! helpers. A namespace grant crosses ubus as one borrowed FD, never a path
//! substituted by a remote process. Reuse UCI's byte-preserving export.
use crate::{Result, bad, mount_plan::Root, wait};
use owrt_platform::{identity, procd::jail::Signals};
use owrt_ubus::{BlobBuf, Connection, status};
use owrt_uci::{Context, Opt, OptionValue, Package, Section};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

const IO: Duration = Duration::from_secs(3);

fn equals(s: &Section, key: &str, value: &str) -> bool {
    s.find_option(key).is_some_and(
        |i| matches!(&s.options[i].value,OptionValue::Str(v) if &v[..]==value.as_bytes()),
    )
}
fn project(pkg: &mut Package, name: &str) -> Result<()> {
    pkg.sections.retain(|s| equals(s, "jail", name));
    for sec in &mut pkg.sections {
        let local = if sec.find_option("jail_device").is_some() {
            "jail_device"
        } else {
            "jail_ifname"
        };
        let rename = sec.find_option(local).is_some();
        let has_device = sec.find_option("device").is_some();
        if rename && sec.find_option("host_device").is_some() {
            return Err(bad("ambiguous host_device"));
        }
        sec.options
            .retain(|o| !(o.name == "jail" || (rename && has_device && o.name == "ifname")));
        if rename {
            for option in &mut sec.options {
                if option.name == local {
                    option.name = "device".into();
                } else if matches!(option.name.as_str(), "device" | "ifname") {
                    option.name = "host_device".into();
                }
            }
        }
    }
    if !pkg
        .sections
        .iter()
        .any(|s| s.ty == "interface" && equals(s, "device", "lo"))
    {
        if pkg.find_section("loopback").is_some() {
            return Err(bad("conflicting loopback section"));
        }
        let options = [
            ("device", "lo"),
            ("proto", "static"),
            ("ipaddr", "127.0.0.1"),
            ("netmask", "255.0.0.0"),
        ]
        .into_iter()
        .map(|(key, value)| Opt {
            name: key.into(),
            value: OptionValue::Str(value.into()),
        })
        .collect();
        pkg.sections.insert(
            0,
            Section {
                name: "loopback".into(),
                ty: "interface".into(),
                anonymous: false,
                options,
            },
        );
    }
    Ok(())
}

pub fn call(
    host: &mut Connection,
    object: &str,
    method: &str,
    b: &BlobBuf,
    fd: Option<BorrowedFd<'_>>,
) -> Result<()> {
    let end = Instant::now() + IO;
    let id = host.lookup_id_until(object, end)?;
    let result = match fd {
        Some(file) => host.invoke_status_with_fd_until(id, method, b.payload(), file, end)?,
        None => host.invoke_status_until(id, method, b.payload(), end)?,
    };
    if result != status::OK {
        return Err(bad(format!("{object}.{method}: ubus status {result}")));
    }
    Ok(())
}

pub fn console(host: &mut Connection, name: &str, root: &mut Root) -> Result<()> {
    use rustix::pty::{self, OpenptFlags};
    let master = pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
    pty::grantpt(&master)?;
    pty::unlockpt(&master)?;
    let slot = pty::ptsname(&master, Vec::new())?;
    let slave = File::from(rustix::fs::open(
        slot.as_c_str(),
        rustix::fs::OFlags::RDWR | rustix::fs::OFlags::NOCTTY | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    )?);
    root.console(slave)?;
    let mut args = BlobBuf::new();
    args.msg_string("name", name);
    call(
        host,
        "container",
        "console_set",
        &args,
        Some(master.as_fd()),
    )
}

struct Directory {
    path: PathBuf,
    key: (u64, u64),
}
impl Directory {
    fn create(path: PathBuf, mode: u32) -> Result<Self> {
        fs::DirBuilder::new().mode(mode).create(&path)?;
        let md = fs::symlink_metadata(&path)?;
        if !md.is_dir() || md.uid() != 0 || md.mode() & 0o022 != 0 {
            return Err(bad("invalid jail directory owner or permissions"));
        }
        Ok(Self {
            path,
            key: (md.dev(), md.ino()),
        })
    }
    fn owned(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|m| (m.dev(), m.ino()) == self.key)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        if self.owned()
            && let Err(e) = fs::remove_dir(&self.path)
        {
            eprintln!(
                "jail: retained private directory {}: {e}",
                self.path.display()
            );
        }
    }
}

// Pin only the two expected generated outputs *before* asking their owner to
// stop. No recursion or symlink traversal. Recheck identity after delete;
// the named service and trusted parent must be the only directory writers.
enum Output {
    Resolver,
    Bus,
}
struct Pending {
    parent: File,
    name: &'static str,
    object: File,
}
impl Pending {
    fn capture(dir: &Directory, kind: Output) -> io::Result<Option<Self>> {
        use rustix::fs::{Mode, OFlags as O, open, openat};
        let flags = O::PATH | O::NOFOLLOW | O::CLOEXEC;
        let parent = File::from(open(&dir.path, flags | O::DIRECTORY, Mode::empty())?);
        let md = parent.metadata()?;
        if (md.dev(), md.ino()) != dir.key {
            return Err(bad("output directory changed"));
        }
        let name = match kind {
            Output::Bus => "ubus.sock",
            Output::Resolver => "resolv.conf.auto",
        };
        let object = match openat(&parent, name, flags, Mode::empty()) {
            Ok(fd) => File::from(fd),
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let ty = object.metadata()?.file_type();
        let correct = match kind {
            Output::Bus => ty.is_socket(),
            Output::Resolver => ty.is_file(),
        };
        if !correct {
            return Err(bad("unexpected generated output type"));
        }
        Ok(Some(Self {
            parent,
            name,
            object,
        }))
    }

    fn remove(self) -> io::Result<()> {
        use rustix::fs::{AtFlags, statat, unlinkat};
        let md = self.object.metadata()?;
        let current = match statat(&self.parent, self.name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            Err(rustix::io::Errno::NOENT) => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        if (current.st_dev, current.st_ino) != (md.dev(), md.ino()) {
            return Err(bad("generated output replaced"));
        }
        unlinkat(&self.parent, self.name, AtFlags::empty())?;
        Ok(())
    }
}

pub struct Network {
    name: String,
    socket: Directory,
    config: Directory,
    resolver: Directory,
    ubus_ids: Option<(u32, u32)>,
    pub subscriber: Option<u32>,
    guest: Option<Connection>,
    ubus_started: bool,
    netifd_started: bool,
}
fn netns(bus: &mut Connection, name: Option<&str>, fd: &File) -> Result<()> {
    let mut fields = BlobBuf::new();
    if let Some(name) = name {
        fields.msg_string("jail", name);
    }
    fields.msg_bool("start", name.is_some());
    call(bus, "network", "netns_updown", &fields, Some(fd.as_fd()))
}

impl Network {
    pub fn prepare(name: &str, root: Option<&mut Root>) -> Result<Self> {
        let shared = Path::new("/var/containers");
        match fs::DirBuilder::new().mode(0o755).create(shared) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e),
        }
        let md = fs::symlink_metadata(shared)?;
        if !md.is_dir() || md.uid() != 0 || md.mode() & 0o022 != 0 {
            return Err(bad("untrusted container directory"));
        }
        let socket = Directory::create(shared.join(format!("ubus-{name}")), 0o755)?;
        let ubus_ids = identity::lookup_user("ubus");
        if let Some((uid, gid)) = ubus_ids {
            std::os::unix::fs::lchown(&socket.path, Some(uid), Some(gid))?;
        }
        let config = Directory::create(
            shared.join(format!("ujail-uci-{}", std::process::id())),
            0o700,
        )?;
        let resolver = Directory::create(format!("/tmp/resolv.conf-{name}.d").into(), 0o755)?;
        if let Some(root) = root {
            root.resolver(File::open(&resolver.path)?)?;
        }
        let pending = Self {
            name: name.into(),
            socket,
            config,
            resolver,
            ubus_ids,
            subscriber: None,
            guest: None,
            ubus_started: false,
            netifd_started: false,
        };
        pending.publish()?;
        Ok(pending)
    }
    fn publish(&self) -> Result<()> {
        let stop = AtomicBool::new(false);
        let mut ctx = Context::new();
        ctx.set_io_budget(IO, &stop);
        let i = owrt_uci::file::load(&mut ctx, "network")
            .map_err(|e| bad(format!("network: {e:?}")))?;
        project(&mut ctx.root[i], &self.name)?;
        if !self.config.owned() {
            return Err(bad("network directory changed"));
        }
        let temp = self.config.path.join("next");
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        let result = (|| -> Result<()> {
            owrt_uci::export::export_package(&mut file, ctx.flags, &ctx.root[i], false)?;
            file.flush()?;
            fs::rename(&temp, self.config.path.join("network"))
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
    fn request(&self, pid: i32, instance: &str) -> BlobBuf {
        let mut b = BlobBuf::new();
        b.msg_string("name", &self.name);
        let instances = b.msg_open_table("instances");
        let section = b.msg_open_table(instance);
        let cmd = b.msg_open_array("command");
        if instance == "ubus" {
            b.msg_string("", "/sbin/ubusd")
                .msg_string("", "-s")
                .msg_string("", &format!("{}/ubus.sock", self.socket.path.display()));
            b.msg_close(cmd);
            if self.ubus_ids.is_some() {
                b.msg_string("user", "ubus").msg_string("group", "ubus");
            }
        } else {
            b.msg_string("", "/sbin/netifd")
                .msg_string("", "-r")
                .msg_string(
                    "",
                    &format!("{}/resolv.conf.auto", self.resolver.path.display()),
                );
            b.msg_close(cmd);
            let env = b.msg_open_table("env");
            b.msg_string("PATH", "/usr/sbin:/usr/bin:/sbin:/bin");
            b.msg_close(env);
            let jail = b.msg_open_table("jail");
            let joins = b.msg_open_array("setns");
            let entry = b.msg_open_table("");
            b.msg_u32("pid", pid as u32);
            let ns = b.msg_open_array("namespaces");
            for name in ["net", "ipc", "uts"] {
                b.msg_string("", name);
            }
            b.msg_close(ns);
            b.msg_close(entry);
            b.msg_close(joins);
            let mounts = b.msg_open_table("mount");
            b.msg_string(
                &format!("{}:/var/run/ubus", self.socket.path.display()),
                "1",
            )
            .msg_string(&self.resolver.path.to_string_lossy(), "1")
            .msg_string(&format!("{}:/etc/config", self.config.path.display()), "0");
            for name in [
                "/bin/cat",
                "/bin/ipcalc.sh",
                "/bin/kill",
                "/bin/ubus",
                "/etc/hotplug.d",
                "/lib/functions",
                "/lib/functions.sh",
                "/lib/netifd",
                "/lib/network",
                "/usr/bin/awk",
                "/usr/bin/killall",
                "/usr/bin/logger",
                "/usr/bin/jshn",
                "/usr/share/libubox/jshn.sh",
                "/sbin/hotplug-call",
                "/sbin/udhcpc",
            ] {
                b.msg_string(name, "0");
            }
            b.msg_close(mounts);
            for flag in ["log", "procfs", "sysfs", "requirejail"] {
                b.msg_bool(flag, true);
            }
            b.msg_close(jail);
            b.msg_bool("stdout", true).msg_bool("stderr", true);
        }
        b.msg_close(section);
        b.msg_close(instances);
        b
    }
    pub fn start(
        &mut self,
        host: &mut Connection,
        pid: i32,
        signals: &Signals,
        held: &mut Vec<i32>,
    ) -> Result<()> {
        let subscriber = host.add_anonymous_object(3000)?;
        let service = host.lookup_id("service", 3000)?;
        host.subscribe(subscriber, service, 3000)?;
        self.subscriber = Some(subscriber);
        host.lookup_id("container", 3000)?;
        let net = File::open(format!("/proc/{pid}/ns/net"))?;
        netns(host, Some(&self.name), &net)?;
        call(host, "container", "add", &self.request(pid, "ubus"), None)?;
        self.ubus_started = true;
        let path = format!("{}/ubus.sock", self.socket.path.display());
        let end = Instant::now() + IO;
        loop {
            let time = end.saturating_duration_since(Instant::now());
            if time.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match Connection::connect_timeout(Some(&path), time) {
                Ok(c) => {
                    self.guest = Some(c);
                    break;
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    wait::pause(signals, Duration::from_millis(20))?;
                    while let Some(signal) = signals.next_signal()? {
                        // A child exit still ends the wait for its netifd.
                        if signal == 17 || crate::supervisor::cancels_setup(signal) {
                            return Err(io::ErrorKind::Interrupted.into());
                        }
                        crate::supervisor::hold(held, signal);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        call(host, "container", "add", &self.request(pid, "netifd"), None)?;
        self.netifd_started = true;
        Ok(())
    }
    pub fn reload(&mut self) -> Result<()> {
        self.publish()?;
        let guest = self
            .guest
            .as_mut()
            .ok_or_else(|| bad("guest bus unavailable"))?;
        call(guest, "network", "reload", &BlobBuf::new(), None)
    }
    pub fn stop(&mut self, host: &mut Connection) {
        if let Some(mut guest) = self.guest.take()
            && let Err(e) =
                File::open("/proc/self/ns/net").and_then(|fd| netns(&mut guest, None, &fd))
        {
            eprintln!("jail: netns shutdown: {e}");
        }
        for (running, instance, dir, kind) in [
            (
                self.netifd_started,
                "netifd",
                &self.resolver,
                Output::Resolver,
            ),
            (self.ubus_started, "ubus", &self.socket, Output::Bus),
        ] {
            if !running {
                continue;
            }
            let pending = Pending::capture(dir, kind);
            let mut b = BlobBuf::new();
            b.msg_string("name", &self.name)
                .msg_string("instance", instance);
            if let Err(e) = call(host, "container", "delete", &b, None) {
                eprintln!("jail: remove {instance}: {e}");
            } else if let Err(e) = pending.and_then(|out| out.map_or(Ok(()), Pending::remove)) {
                eprintln!("jail: retained {instance} output: {e}");
            }
        }
    }
}
impl Drop for Network {
    fn drop(&mut self) {
        if self.config.owned() {
            let _ = fs::remove_file(self.config.path.join("network"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_remove_our_generated_output() {
        let path = std::env::temp_dir().join(format!("ujail-output-test-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        let md = fs::metadata(&path).unwrap();
        let dir = Directory {
            path,
            key: (md.dev(), md.ino()),
        };
        let file = dir.path.join("resolv.conf.auto");
        fs::write(&file, "first").unwrap();
        let first = Pending::capture(&dir, Output::Resolver).unwrap().unwrap();
        fs::remove_file(&file).unwrap();
        fs::write(&file, "second").unwrap();
        assert!(first.remove().is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "second");
        Pending::capture(&dir, Output::Resolver)
            .unwrap()
            .unwrap()
            .remove()
            .unwrap();
        assert!(!file.exists());
        std::os::unix::fs::symlink("missing", &file).unwrap();
        assert!(Pending::capture(&dir, Output::Resolver).is_err());
        fs::remove_file(&file).unwrap();
    }
    #[test]
    fn loopback_and_selected_jail_only() {
        let mut p = Package::new("network");
        for name in ["other", "own"] {
            let options = [
                ("device", "eth0"),
                ("ifname", "ignored"),
                ("jail", name),
                ("jail_device", "eth1"),
            ]
            .into_iter()
            .map(|(k, v)| Opt {
                name: k.into(),
                value: OptionValue::Str(v.into()),
            })
            .collect();
            p.sections.push(Section {
                name: name.into(),
                ty: "interface".into(),
                anonymous: false,
                options,
            });
        }
        project(&mut p, "own").unwrap();
        assert_eq!(p.sections.len(), 2);
        assert!(equals(&p.sections[0], "device", "lo"));
        assert!(equals(&p.sections[1], "device", "eth1"));
        assert!(equals(&p.sections[1], "host_device", "eth0"));
        assert_eq!(p.sections[1].options.len(), 2);
    }
}
