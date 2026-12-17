//! A single child, a single reap owner, an explicit gate between create and
//! start, a bounded signal/control pump, and a single teardown path.
use crate::{
    Result, Worker, bad, cgroup,
    cli::Args,
    hooks::Hooks,
    network::Network,
    oci::{Document, Parent},
    wait,
};
use owrt_platform::procd::jail::{Child, Launcher, Signals};
use owrt_platform::procd::process::{Notice, is_notice, notice_readiness_after};
use owrt_ubus::{BlobBuf, Connection, Incoming, MsgType, Request, blob, status};
use rustix::event::{PollFd, PollFlags};
use rustix::fs::{AtFlags, Mode, OFlags, linkat, open, openat, statat, unlinkat};
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Whether a signal that reaches the supervisor before the payload runs
/// ends the setup. Only SIGTERM, procd's stop request, does; notices are
/// held for the payload (`hold`). procd forwards `service signal` to the
/// jail, and dnsmasq's reload sends SIGHUP right after the restart it
/// requested. Cancelling on that HUP made the new jail exit 1, and procd
/// respawned dnsmasq 5 s later with no DNS or DHCP meanwhile. Upstream ujail
/// drops such a signal instead, which loses the reload it asked for.
pub(crate) fn cancels_setup(signal: i32) -> bool {
    signal == 15
}

/// How often held notices are retried while the payload starts.
const HELD_POLL: Duration = Duration::from_millis(20);

/// Keep a notice that arrived during setup for the payload, once per kind
/// like a pending kernel signal. Anything else (SIGCHLD) is dropped: the
/// gate reports the worker's death.
pub(crate) fn hold(held: &mut Vec<i32>, signal: i32) {
    if is_notice(signal) && !held.contains(&signal) {
        held.push(signal);
    }
}

// Only a fully written, successfully linked file owns a public name. Hold
// both pins through teardown, so neither directory changes nor inode reuse
// can redirect the cleanup of a long-running service.
struct PidFile {
    parent: OwnedFd,
    name: OsString,
    file: File,
    value: String,
}
impl PidFile {
    fn create(path: PathBuf, pid: i32) -> Result<Self> {
        Self::publish(path, pid, File::write_all)
    }

    fn publish(
        path: PathBuf,
        pid: i32,
        write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    ) -> Result<Self> {
        let name = path
            .file_name()
            .ok_or_else(|| bad("missing PID filename"))?
            .to_owned();
        let parent = open(
            path.parent().ok_or_else(|| bad("missing PID directory"))?,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut file = File::from(openat(
            &parent,
            ".",
            OFlags::TMPFILE | OFlags::RDWR | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o644),
        )?);
        let value = format!("{pid}\n");
        write(&mut file, value.as_bytes())?;
        if file.metadata()?.len() != value.len() as u64 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        // Never overwrite, even if a different owner arrived during the write.
        // On any failure the unnamed inode goes away on close, without unlink.
        linkat(&file, "", &parent, &name, AtFlags::EMPTY_PATH)?;
        Ok(Self {
            parent,
            name,
            file,
            value,
        })
    }
}
impl Drop for PidFile {
    fn drop(&mut self) {
        // The longest i32, including its sign and newline, fits with room
        // to detect extra data. Read the original, never a replacement.
        let mut data = [0; 16];
        if let Ok(md) = self.file.metadata()
            && md.len() == self.value.len() as u64
            && let Ok(n) = self.file.read_at(&mut data, 0)
            && &data[..n] == self.value.as_bytes()
            && let Ok(entry) = statat(&self.parent, &self.name, AtFlags::SYMLINK_NOFOLLOW)
            && (entry.st_dev, entry.st_ino) == (md.dev(), md.ino())
        {
            // Linux has no compare-and-unlink. Require a trusted single
            // writer in the PID directory during this final pair of calls.
            let _ = unlinkat(&self.parent, &self.name, AtFlags::empty());
        }
    }
}

fn task_file(pid: i32, file: &str, data: &str) -> Result<()> {
    let mut out = OpenOptions::new()
        .write(true)
        .open(format!("/proc/{pid}/{file}"))?;
    if out.write(data.as_bytes())? != data.len() {
        return Err(io::ErrorKind::WriteZero.into());
    }
    Ok(())
}

// Only Created owns a start gate. Sending start consumes it exactly once.
enum Phase {
    Creating,
    Created(UnixStream),
    Running,
}
impl Phase {
    fn name(&self) -> &'static str {
        match self {
            Self::Creating => "creating",
            Self::Created(_) => "created",
            Self::Running => "running",
        }
    }
}
struct Object {
    id: u32,
    doc: Document,
}
impl Object {
    fn register(host: &mut Connection, doc: Document) -> Result<Self> {
        let methods: &[(&str, &[(&str, MsgType)])] = &[
            ("start", &[]),
            ("state", &[]),
            ("kill", &[("signal", MsgType::Int32)]),
        ];
        let id = host.add_object(&format!("container.{}", doc.id), methods, 3000)?;
        Ok(Self { id, doc })
    }
    fn state(&self, phase: &Phase, pid: i32) -> BlobBuf {
        let mut b = BlobBuf::new();
        b.msg_string("ociVersion", "1.0.2")
            .msg_string("id", &self.doc.id)
            .msg_string("status", phase.name());
        if !matches!(phase, Phase::Creating) {
            b.msg_u32("pid", pid as u32);
        }
        b.msg_string("bundle", &self.doc.bundle);
        if !self.doc.annotations.is_empty() {
            let t = b.msg_open_table("annotations");
            for (key, value) in &self.doc.annotations {
                b.msg_string(key, value);
            }
            b.msg_close(t);
        }
        b
    }
}

pub struct Runtime {
    host: Connection,
    object: Option<Object>,
    network: Option<Network>,
    timeout: Duration,
    escalation: Option<Instant>,
    phase: Phase,
    pidfile: Option<PidFile>,
    group: Option<cgroup::Group>,
    poststart: Hooks,
    poststop: Hooks,
    /// Notices that arrived before the payload could take them, in order.
    /// They are forwarded once it runs and handles them; see `forward`.
    held: Vec<i32>,
    /// When the payload was exec'd: its grace for installing handlers
    /// starts here, not at the fork that preceded the jail setup.
    running_since: Option<Instant>,
}
impl Runtime {
    pub fn new(
        mut host: Connection,
        parent: &mut Parent,
        network: Option<Network>,
        timeout: Duration,
    ) -> Result<Self> {
        host.set_server_io_timeout(Duration::from_secs(2));
        let object = parent
            .document
            .take()
            .map(|doc| Object::register(&mut host, doc))
            .transpose()?;
        Ok(Self {
            host,
            object,
            network,
            timeout,
            escalation: None,
            phase: Phase::Creating,
            pidfile: None,
            group: None,
            poststart: std::mem::take(&mut parent.hooks.poststart),
            poststop: std::mem::take(&mut parent.hooks.poststop),
            held: Vec::new(),
            running_since: None,
        })
    }
    fn signal(&mut self, child: &Child, number: i32) -> Result<()> {
        child.signal(number)?;
        if number == 15 {
            self.escalation
                .get_or_insert_with(|| Instant::now() + self.timeout);
        }
        Ok(())
    }
    /// Forward a signal to the payload. A notice (SIGHUP, SIGUSR1, ...) that
    /// the payload cannot take yet -- it has not been started or exec'd, or
    /// has no handler yet -- is held rather than killing it with the default
    /// action; see `notice_readiness`.
    fn forward(&mut self, child: &Child, number: i32) -> Result<()> {
        if is_notice(number) && (!self.held.is_empty() || !self.can_take(child, number)) {
            hold(&mut self.held, number);
            return Ok(());
        }
        self.signal(child, number)
    }
    fn can_take(&self, child: &Child, number: i32) -> bool {
        let age = self
            .running_since
            .map(|t| t.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
        notice_readiness_after(child.id(), number, age) != Notice::Hold
    }
    /// Forward held notices, in order, as soon as the payload can take each.
    fn release_held(&mut self, child: &Child) -> Result<()> {
        while let Some(&number) = self.held.first() {
            if !self.can_take(child, number) {
                break;
            }
            self.held.remove(0);
            self.signal(child, number)?;
        }
        Ok(())
    }
    fn start(&mut self, child: &Child, signals: &Signals) -> Result<()> {
        let Phase::Created(mut gate) = std::mem::replace(&mut self.phase, Phase::Creating) else {
            return Err(bad("container not startable"));
        };
        if self.escalation.is_some() {
            return Err(bad("container stopping"));
        }
        gate.write_all(b"!")?;
        Self::expect(&mut gate, signals, b'x', &mut self.held)?;
        // A CLOEXEC close (or process death) terminates the protocol. Never
        // start a poststart hook after a reported exec/filter setup failure.
        Self::expect(&mut gate, signals, 0, &mut self.held)?;
        drop(gate);
        self.phase = Phase::Running;
        self.running_since = Some(Instant::now());
        std::mem::take(&mut self.poststart).run(signals, Some(child), &mut self.held)
    }
    fn dispatch(&mut self, child: &Child, req: &Request) -> Result<bool> {
        let mut start = false;
        let code = if let Some(obj) = self.object.as_ref().filter(|o| o.id == req.objid) {
            match req.method.as_str() {
                "state" => {
                    let data = obj.state(&self.phase, child.id());
                    self.host
                        .reply_data_status(req, data.payload(), status::OK)?;
                    return Ok(false);
                }
                "start" if matches!(self.phase, Phase::Created(_)) && self.escalation.is_none() => {
                    start = true;
                    status::OK
                }
                "start" => status::INVALID_ARGUMENT,
                "kill" if matches!(self.phase, Phase::Creating) => status::NOT_FOUND,
                "kill" => {
                    let number = blob::fields(&req.data)
                        .find(|f| f.name == "signal")
                        .map_or(Some(15), |f| f.as_u32());
                    match number {
                        Some(n) if n <= 64 => match self.signal(child, n as i32) {
                            Ok(()) => status::OK,
                            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                                status::PERMISSION_DENIED
                            }
                            Err(_) => status::NOT_FOUND,
                        },
                        _ => status::INVALID_ARGUMENT,
                    }
                }
                _ => status::METHOD_NOT_FOUND,
            }
        } else if let Some(network) = self
            .network
            .as_mut()
            .filter(|n| n.subscriber == Some(req.objid))
        {
            if req.method == "config.change"
                && blob::fields(&req.data)
                    .any(|f| f.name == "config" && f.as_str() == Some("network"))
                && let Err(e) = network.reload()
            {
                eprintln!("jail: network reload: {e}");
            }
            status::OK
        } else {
            status::NOT_FOUND
        };
        self.host.reply_status(req, code, None)?;
        Ok(start)
    }

    fn expect(
        gate: &mut UnixStream,
        signals: &Signals,
        token: u8,
        held: &mut Vec<i32>,
    ) -> Result<()> {
        // Hooks have their own timeouts. Parent cancellation never waits on a
        // blocked setup read; a closed launch socket is always an error.
        loop {
            let mut fds = [
                PollFd::new(signals, PollFlags::IN),
                PollFd::new(&*gate, PollFlags::IN),
            ];
            wait::wait(&mut fds, None)?;
            let ready = !fds[1].revents().is_empty();
            while let Some(signal) = signals.next_signal()? {
                if cancels_setup(signal) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                hold(held, signal);
            }
            if ready {
                let mut b = [0u8];
                if token == 0 {
                    return match gate.read(&mut b)? {
                        0 => Ok(()),
                        _ => Err(bad("worker exec failed")),
                    };
                }
                gate.read_exact(&mut b).map_err(|e| {
                    io::Error::new(
                        e.kind(),
                        format!("worker stopped before {}: {e}", char::from(token)),
                    )
                })?;
                return if b[0] == token {
                    Ok(())
                } else {
                    Err(bad("child not ready"))
                };
            }
        }
    }
    fn supervise(
        &mut self,
        (mut child, mut gate): (Child, UnixStream),
        signals: &Signals,
        mut args: Args,
        parent: Parent,
    ) -> Result<i32> {
        Self::expect(&mut gate, signals, b'i', &mut self.held)?;
        let pid = child.id();
        if let Some(value) = parent.oom {
            task_file(pid, "oom_score_adj", &value.to_string())?;
        }
        if let Some(plan) = parent.groups {
            self.group = Some(plan.apply(pid)?);
        }
        if let Some(ids) = parent.mapping {
            task_file(pid, "setgroups", "allow")?;
            task_file(pid, "uid_map", &ids.uid)?;
            task_file(pid, "gid_map", &ids.gid)?;
        }
        if let Some(net) = &mut self.network {
            net.start(&mut self.host, pid, signals, &mut self.held)?;
        }
        if let Some(name) = args.pidfile.take() {
            self.pidfile = Some(PidFile::create(name, pid)?);
        }
        parent
            .hooks
            .create_runtime
            .run(signals, Some(&child), &mut self.held)?;
        gate.write_all(b"O")?;
        Self::expect(&mut gate, signals, b'r', &mut self.held)?;
        self.phase = Phase::Created(gate);
        let immediate = self.object.is_none() || args.immediate;
        drop(args);
        if immediate {
            self.start(&child, signals)?;
        }
        loop {
            if let Some(status) = child.poll()? {
                return Ok(status);
            }
            if self.escalation.is_some_and(|end| Instant::now() >= end) {
                child.signal(9)?;
                self.escalation = None;
            }
            let active = self.object.is_some() || self.network.is_some();
            let mut timeout = self
                .escalation
                .map(|end| end.saturating_duration_since(Instant::now()));
            // Before `start` the payload cannot take anything; poll only
            // once it runs, or a created-but-never-started container spins.
            if !self.held.is_empty() && self.running_since.is_some() {
                timeout = Some(timeout.map_or(HELD_POLL, |t| t.min(HELD_POLL)));
            }
            if !(active && self.host.has_pending()) {
                let mut fds = [
                    PollFd::new(signals, PollFlags::IN),
                    PollFd::new(&self.host, PollFlags::IN),
                ];
                wait::wait(&mut fds[..if active { 2 } else { 1 }], timeout)?;
            }
            for _ in 0..64 {
                let Some(sig) = signals.next_signal()? else {
                    break;
                };
                if sig != 17 {
                    self.forward(&child, sig)?;
                }
            }
            self.release_held(&child)?;
            if active {
                for _ in 0..16 {
                    let Some(msg) = self.host.incoming_if_complete()? else {
                        break;
                    };
                    if let Incoming::Invoke(req) = msg {
                        let start = self.dispatch(&child, &req)?;
                        self.host.recycle_request(req);
                        if start {
                            self.start(&child, signals)?;
                        }
                    }
                }
            }
        }
    }
    pub fn run(
        mut self,
        launcher: Launcher<Worker>,
        mut worker: Worker,
        args: Args,
        parent: Parent,
    ) -> Result<i32> {
        let ns = args.ns.pin()?;
        worker.mount_root = ns.mount_root;
        let child = launcher.spawn(
            ns.flags & !(rustix::thread::LinkNameSpaceType::ControlGroup as u32),
            ns.joins,
            worker,
        )?;
        let result = self.supervise(child, launcher.signals(), args, parent);
        // Child has been reaped (or killed and reaped) before any lease drops.
        if let Some(network) = &mut self.network {
            network.stop(&mut self.host);
        }
        if let Err(e) = self.poststop.run(launcher.signals(), None, &mut Vec::new()) {
            eprintln!("jail: poststop: {e}");
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_sigterm_cancels_setup() {
        // SIGHUP (a reload), SIGINT (the NTP notice), SIGUSR1/2 and SIGCHLD
        // arriving before the payload runs leave the start going.
        for signal in [1, 2, 3, 10, 12, 17] {
            assert!(!cancels_setup(signal), "signal {signal}");
        }
        assert!(cancels_setup(15));
    }

    #[test]
    fn setup_holds_each_notice_once_and_drops_child_exits() {
        let mut held = Vec::new();
        for signal in [1, 17, 10, 1, 2] {
            hold(&mut held, signal);
        }
        assert_eq!(held, [1, 10, 2]);
    }

    #[test]
    fn pid_publication_is_all_or_nothing_and_retryable() {
        let dir = std::env::temp_dir().join(format!("ujail-write-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("child.pid");
        let incomplete = PidFile::publish(path.clone(), 4321, |file, bytes| {
            file.write_all(&bytes[..4])
        });
        assert_eq!(incomplete.err().unwrap().kind(), io::ErrorKind::WriteZero);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        for quota in 0..=5 {
            let result = PidFile::publish(path.clone(), 4321, |file, bytes| {
                assert_eq!(bytes, b"4321\n");
                file.write_all(&bytes[..quota])?;
                assert_eq!(file.metadata()?.len(), quota as u64);
                // Even a complete record stays private until write returns.
                assert_eq!(fs::read_dir(&dir)?.count(), 0);
                if quota < bytes.len() {
                    return Err(io::ErrorKind::StorageFull.into());
                }
                Ok(())
            });
            if quota < 5 {
                assert_eq!(result.err().unwrap().kind(), io::ErrorKind::StorageFull);
            } else {
                let owner = result.unwrap();
                assert_eq!(fs::read(&path).unwrap(), b"4321\n");
                drop(owner);
            }
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
            let retry = PidFile::create(path.clone(), 4321).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"4321\n");
            drop(retry);
            assert!(!path.try_exists().unwrap());
        }
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn pid_lease_preserves_other_owners_and_edits() {
        let dir = std::env::temp_dir().join(format!("ujail-owner-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("child.pid");
        // A competing creator wins between staging and publication.
        let result = PidFile::publish(path.clone(), 4321, |file, bytes| {
            file.write_all(bytes)?;
            fs::write(&path, "other")
        });
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            PidFile::create(path.clone(), 4321).err().unwrap().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&path).unwrap(), b"other");
        fs::remove_file(&path).unwrap();

        // A replacement may have the same PID. A retained inode may have
        // been edited in place. Neither is ours to delete.
        for replace in [true, false] {
            let lease = PidFile::create(path.clone(), 4321).unwrap();
            let content = if replace {
                fs::remove_file(&path).unwrap();
                "4321\n"
            } else {
                "3210\n"
            };
            fs::write(&path, content).unwrap();
            drop(lease);
            assert_eq!(fs::read(&path).unwrap(), content.as_bytes());
            fs::remove_file(&path).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }
}
