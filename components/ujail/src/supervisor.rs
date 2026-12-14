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
use owrt_ubus::{BlobBuf, Connection, Incoming, MsgType, Request, blob, status};
use rustix::event::{PollFd, PollFlags};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct PidFile {
    name: PathBuf,
    key: (u64, u64),
    value: String,
}
impl PidFile {
    fn create(name: PathBuf, pid: i32) -> Result<Self> {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o644)
            .open(&name)?;
        let md = file.metadata()?;
        let guard = Self {
            name,
            key: (md.dev(), md.ino()),
            value: format!("{pid}\n"),
        };
        file.write_all(guard.value.as_bytes())?;
        Ok(guard)
    }
}
impl Drop for PidFile {
    fn drop(&mut self) {
        if let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(&self.name)
            && let Ok(md) = file.metadata()
            && (md.dev(), md.ino()) == self.key
            && md.is_file()
        {
            let mut value = String::new();
            if file.take(32).read_to_string(&mut value).is_ok() && value == self.value {
                let _ = fs::remove_file(&self.name);
            }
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
    fn start(&mut self, child: &Child, signals: &Signals) -> Result<()> {
        let Phase::Created(mut gate) = std::mem::replace(&mut self.phase, Phase::Creating) else {
            return Err(bad("container not startable"));
        };
        if self.escalation.is_some() {
            return Err(bad("container stopping"));
        }
        gate.write_all(b"!")?;
        Self::expect(&mut gate, signals, b'x')?;
        // A CLOEXEC close (or process death) terminates the protocol. Never
        // start a poststart hook after a reported exec/filter setup failure.
        Self::expect(&mut gate, signals, 0)?;
        drop(gate);
        self.phase = Phase::Running;
        std::mem::take(&mut self.poststart).run(signals, Some(child))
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

    fn expect(gate: &mut UnixStream, signals: &Signals, token: u8) -> Result<()> {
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
                if signal != 17 {
                    return Err(io::ErrorKind::Interrupted.into());
                }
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
        Self::expect(&mut gate, signals, b'i')?;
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
            net.start(&mut self.host, pid, signals)?;
        }
        if let Some(name) = args.pidfile.take() {
            self.pidfile = Some(PidFile::create(name, pid)?);
        }
        parent.hooks.create_runtime.run(signals, Some(&child))?;
        gate.write_all(b"O")?;
        Self::expect(&mut gate, signals, b'r')?;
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
            let timeout = self
                .escalation
                .map(|end| end.saturating_duration_since(Instant::now()));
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
                    self.signal(&child, sig)?;
                }
            }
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
        if let Err(e) = self.poststop.run(launcher.signals(), None) {
            eprintln!("jail: poststop: {e}");
        }
        result
    }
}
