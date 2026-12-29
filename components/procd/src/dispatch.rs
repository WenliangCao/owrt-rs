//! `hotplug-dispatch.c`: one `hotplug.<subsystem>` ubus object per
//! /etc/hotplug.d directory (plus `button`, which is never removed), each
//! with a single `call {env: Array}` method that sources every script in
//! that directory, one child at a time, 50 ms apart, as
//! `/bin/sh -c ". /lib/functions.sh\n. <script>\n"` with the caller's
//! variables merged into procd's own environment.
//!
//! Following 25.12.7, per-call input is a string array; only named hotplug values
//! used by dnsmasq and ntpd can be added. Inherited process values win;
//! `ASYNC=0` makes the whole call NOT_SUPPORTED. An empty script directory
//! is a successful no-op. inotify on /etc/hotplug.d keeps the object set in
//! step with directory creation/removal at runtime.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, Stdio};

use owrt_ubus::blob::{Field, MsgType};

pub const BASEDIR: &str = "/etc/hotplug.d";
// The exact versioned path is the opt-in ABI, not merely the existence of
// an older owrt-init. No descriptor read is added to PID 1's event loop.
const NATIVE_LAUNCHER: &str = "/usr/libexec/owrt-hotplug-dispatch-v1";
const PREFIX: &str = "hotplug.";
/// The gap between two scripts of one call (`uloop_timeout_set(.., 50)`).
const STEP_MS: i64 = 50;

/// The C body: the hook sees no positional parameters and no variable of
/// ours, so a caller's `script=` entry reaches it. The path is quoted
/// rather than spliced in raw.
fn legacy_body(functions: &str, script: &str) -> String {
    format!(". {functions}\n. '{}'\n", script.replace('\'', "'\\''"))
}

fn spawn_hook<T>(script: &str, mut attempt: impl FnMut(Command) -> io::Result<T>) -> io::Result<T> {
    let mut native = Command::new(NATIVE_LAUNCHER);
    native.arg(script);
    attempt(native).or_else(|error| {
        if error.kind() != io::ErrorKind::NotFound {
            return Err(error);
        }
        let mut legacy = Command::new("/bin/sh");
        legacy
            .arg("-c")
            .arg(legacy_body("/lib/functions.sh", script));
        attempt(legacy)
    })
}

pub const HOTPLUG_METHODS: &[(&str, &[(&str, MsgType)])] = &[("call", &[("env", MsgType::Array)])];

const IN_CREATE: u32 = 0x100;
const IN_DELETE: u32 = 0x200;
const IN_MOVED_FROM: u32 = 0x40;
const IN_MOVED_TO: u32 = 0x80;
const IN_ISDIR: u32 = 0x4000_0000;

// A hotplug call runs at most one child at a time. Bound both the
// number of outstanding jobs and the heap owned by their scripts/env.
const MAX_JOBS: usize = 64;
const JOB_BYTES: usize = owrt_ubus::msg::MAX_MSGLEN;

/// One `call` in flight: the remaining scripts and the child running now.
struct Job {
    scripts: Vec<String>,
    retained: usize,
    next: usize,
    envp: Vec<(OsString, OsString)>,
    child: Option<i32>,
    /// Next script may start at this time (the 50 ms gap).
    at: i64,
}

#[derive(Default)]
pub struct Dispatch {
    /// subsystem -> registered object id.
    pub objects: BTreeMap<String, u32>,
    inotify: Option<OwnedFd>,
    jobs: Vec<Job>,
    /// Latest desired state per subsystem, in fair retry order.
    pending: VecDeque<(String, bool, i64)>,
}

fn valid_env_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .enumerate()
            .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
}

/// Published hotplug.call ABI. This list is for ubus callers only; kernel
/// uevents and the supervisor's inherited environment have different origins.
fn allowed_hotplug_name(name: &str) -> bool {
    matches!(
        name,
        "ACTION"
            | "MACADDR"
            | "IPADDR"
            | "HOSTNAME"
            | "TFTP_SIZE"
            | "TFTP_ADDR"
            | "TFTP_PATH"
            | "stratum"
            | "offset"
            | "freq_drift_ppm"
            | "poll_interval"
    ) || name
        .strip_prefix("DNSMASQ_")
        .is_some_and(|rest| !rest.is_empty())
}

/// Validate the entire string array before using any caller fields.
fn merge_environment(env_attr: Field<'_>, envp: &mut Vec<(OsString, OsString)>) -> Result<(), i32> {
    use owrt_ubus::{blob::attr_at, msg::status};

    let mut at = 0;
    let mut synchronous = false;
    while at < env_attr.data.len() {
        let (attr, next) = attr_at(env_attr.data, at).ok_or(status::INVALID_ARGUMENT)?;
        let field = attr.field().ok_or(status::INVALID_ARGUMENT)?;
        if field.data.last() != Some(&0) {
            return Err(status::INVALID_ARGUMENT);
        }
        let bytes = field.as_bytes().ok_or(status::INVALID_ARGUMENT)?;
        synchronous |= bytes == b"ASYNC=0";
        at = next;
    }
    if synchronous {
        return Err(status::NOT_SUPPORTED);
    }

    for field in env_attr.children() {
        let Some(entry) = field.as_bytes() else {
            continue;
        };
        let Some(equal) = entry.iter().position(|&byte| byte == b'=') else {
            continue;
        };
        let (key, tail) = entry.split_at(equal);
        let value = &tail[1..];
        let Ok(key) = std::str::from_utf8(key) else {
            continue;
        };
        if !valid_env_name(key) || !allowed_hotplug_name(key) {
            continue;
        }
        // Inherited values win, followed by the first caller value.
        if !envp.iter().any(|(name, _)| name == OsStr::new(key)) {
            envp.push((key.into(), OsStr::from_bytes(value).to_owned()));
        }
    }
    Ok(())
}

/// The subsystem directories the object set starts from.
fn scan_subsystems() -> Vec<String> {
    let mut out = vec!["button".to_string()];
    if let Ok(dir) = std::fs::read_dir(BASEDIR) {
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) && !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

impl Dispatch {
    pub fn new() -> Dispatch {
        use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
        let inotify = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)
            .ok()
            .and_then(|fd| {
                let events = WatchFlags::CREATE
                    | WatchFlags::DELETE
                    | WatchFlags::MOVED_TO
                    | WatchFlags::MOVED_FROM;
                inotify::add_watch(&fd, BASEDIR, events).ok().map(|_| fd)
            });
        Dispatch {
            objects: BTreeMap::new(),
            inotify,
            jobs: Vec::new(),
            pending: VecDeque::new(),
        }
    }

    /// The /etc/hotplug.d inotify fd, for the main loop's poll set.
    pub fn inotify_fd(&self) -> Option<std::os::fd::RawFd> {
        use std::os::fd::AsRawFd;
        self.inotify.as_ref().map(|f| f.as_raw_fd())
    }

    /// Queue the initial object set (`init_subsystems`). The caller gives
    /// each path one attempt before rcS, maintaining supervision in between.
    pub fn register_all(&mut self) -> usize {
        for name in scan_subsystems() {
            self.queue_change(&name, true);
        }
        self.pending.len()
    }

    fn queue_change(&mut self, name: &str, present: bool) {
        // C's button object survives removal of its directory.
        if !present && name == "button" {
            return;
        }
        if let Some((_, desired, _)) = self.pending.iter_mut().find(|(n, _, _)| n == name) {
            *desired = present;
        } else if self.objects.contains_key(name) != present {
            self.pending.push_back((name.to_owned(), present, 0));
        }
    }

    /// Retry one object operation, never a whole directory batch. Keep the
    /// desired state on failure; duplicate inotify does not reset backoff.
    pub fn pump_registration(&mut self, conn: &mut owrt_ubus::conn::Connection, now: i64) -> bool {
        use owrt_ubus::{conn::error_status, msg::status};
        let Some(index) = self.pending.iter().position(|(_, _, at)| *at <= now) else {
            return false;
        };
        let (name, present, _) = self.pending.remove(index).unwrap();
        let result = if present {
            if self.objects.contains_key(&name) {
                return true;
            }
            conn.add_object(&format!("{PREFIX}{name}"), HOTPLUG_METHODS, 1000)
                .map(|id| {
                    self.objects.insert(name.clone(), id);
                })
        } else {
            let Some(&id) = self.objects.get(&name) else {
                return true;
            };
            let result = conn.remove_object(id, 1000);
            if result.is_ok()
                || result
                    .as_ref()
                    .is_err_and(|e| error_status(e) == Some(status::NOT_FOUND))
            {
                self.objects.remove(&name);
                Ok(())
            } else {
                result
            }
        };
        if let Err(error) = result {
            log!(
                crate::sys::LOG_ERR,
                "failed to update hotplug.{name}: {error}"
            );
            // ADD_OBJECT may have succeeded even if its acknowledgement was
            // lost. Reconnect to release those connection-owned objects;
            // a blind retry could collide forever with our unknown old id.
            if error_status(&error) == Some(status::TIMEOUT) {
                let _ = conn.shutdown();
            }
            self.pending.push_back((name, present, now + 2000));
        }
        true
    }

    pub fn next_registration_ms(&self, now: i64) -> Option<i32> {
        self.pending
            .iter()
            .map(|(_, _, at)| *at)
            .min()
            .map(|at| (at - now).clamp(0, i64::from(i32::MAX)) as i32)
    }

    /// After a reconnect every id is stale; replay current directories.
    pub fn reregister(&mut self) {
        self.objects.clear();
        self.pending.clear();
        self.register_all();
    }

    /// Which subsystem an incoming invoke's objid belongs to.
    pub fn subsystem_of(&self, objid: u32) -> Option<&str> {
        self.objects
            .iter()
            .find(|(_, id)| **id == objid)
            .map(|(n, _)| n.as_str())
    }

    /// `hotplug_call`. Returns a ubus status.
    pub fn call(&mut self, subsys: &str, req_data: &[u8], now: i64) -> i32 {
        use owrt_ubus::msg::status;
        let mut env_attr = None;
        for f in owrt_ubus::blob::fields(req_data) {
            if f.name == "env" && f.ty == MsgType::Array as u32 {
                env_attr = Some(f);
            }
        }
        let Some(env_attr) = env_attr else {
            return status::INVALID_ARGUMENT;
        };
        // Preserve inherited OS bytes; vars() panics on non-UTF8 environments.
        let mut envp = std::env::vars_os().collect();
        if let Err(status) = merge_environment(env_attr, &mut envp) {
            return status;
        }
        let dir = format!("{BASEDIR}/{subsys}");
        // glob("<dir>/*") does not exclude directories: the C hands a
        // subdirectory to `sh -c ". <dir>"` too (which fails harmlessly into
        // /dev/null). Filtering them out changed the script count and the
        // 50 ms cadence, so they stay in.
        let scripts = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path().to_string_lossy().into_owned());
        self.queue_scripts(envp, scripts, now, MAX_JOBS, JOB_BYTES)
    }

    fn queue_scripts(
        &mut self,
        envp: Vec<(OsString, OsString)>,
        paths: impl Iterator<Item = String>,
        now: i64,
        max_jobs: usize,
        max_bytes: usize,
    ) -> i32 {
        use owrt_ubus::msg::status;
        let mut paths = paths.peekable();
        if paths.peek().is_none() {
            // No scripts remains a successful no-op even at capacity.
            return status::OK;
        }
        if self.jobs.len() >= max_jobs {
            return status::UNKNOWN_ERROR;
        }
        let held: usize = self.jobs.iter().map(|job| job.retained).sum();
        let room = max_bytes.saturating_sub(held);
        let mut bytes = envp.capacity() * size_of::<(OsString, OsString)>()
            + envp
                .iter()
                .map(|(k, v)| k.capacity() + v.capacity())
                .sum::<usize>();
        let mut scripts = Vec::new();
        for path in paths {
            bytes = bytes.saturating_add(path.capacity());
            if bytes > room {
                return status::UNKNOWN_ERROR;
            }
            scripts.push(path);
            if scripts.capacity() * size_of::<String>() > room - bytes {
                return status::UNKNOWN_ERROR;
            }
        }
        scripts.sort();
        // Neither the script paths nor environment change after admission.
        self.jobs.push(Job {
            retained: bytes + scripts.capacity() * size_of::<String>(),
            scripts,
            next: 0,
            envp,
            child: None,
            at: now + STEP_MS,
        });
        status::OK
    }

    fn retire_finished(&mut self) {
        self.jobs
            .retain(|j| j.child.is_some() || j.next < j.scripts.len());
    }

    /// Route a reaped pid. The next script waits STEP_MS.
    pub fn reaped(&mut self, pid: i32, now: i64) -> bool {
        for j in self.jobs.iter_mut() {
            if j.child == Some(pid) {
                j.child = None;
                j.at = now + STEP_MS;
                return true;
            }
        }
        false
    }

    /// No script call in flight or waiting for its 50 ms gap. inotify events
    /// still wake the loop through its descriptor.
    pub fn is_idle(&self) -> bool {
        self.jobs.is_empty()
    }

    /// Start due scripts and process inotify (`hotplug_exec` +
    /// `inotify_read_handler`).
    pub fn pump(&mut self, conn: &mut owrt_ubus::conn::Connection, now: i64, read_inotify: bool) {
        for j in self.jobs.iter_mut() {
            if j.child.is_some() || now < j.at {
                continue;
            }
            if j.next >= j.scripts.len() {
                continue; // collected below
            }
            let script = &j.scripts[j.next];
            j.next += 1;
            let launch = |mut command: Command| {
                command.env_clear();
                for (key, value) in &j.envp {
                    command.env(key, value);
                }
                command
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                crate::proc::inherit_ignored_sigpipe(&mut command);
                command.spawn()
            };
            let result = spawn_hook(script, launch);
            match result {
                Ok(child) => {
                    j.child = Some(child.id() as i32);
                    drop(child);
                }
                Err(e) => log!(crate::sys::LOG_ERR, "Failed to execute script: {e}"),
            }
        }
        self.retire_finished();

        if read_inotify {
            self.read_changes();
        }
        self.pump_registration(conn, now);
    }

    fn read_changes(&mut self) {
        // inotify: directory create/remove tracks the object set.
        let Some(fd) = self.inotify.as_ref() else {
            return;
        };
        let mut buf = [0u8; 4096];
        // One buffer per maintenance pass retains the existing fairness bound.
        {
            let Ok(n) = rustix::io::read(fd, &mut buf) else {
                return;
            };
            if n == 0 {
                return;
            }
            let mut off = 0usize;
            // struct inotify_event: wd i32, mask u32, cookie u32, len u32, name[].
            while off + 16 <= n {
                let mask = u32::from_ne_bytes(buf[off + 4..off + 8].try_into().unwrap());
                let len = u32::from_ne_bytes(buf[off + 12..off + 16].try_into().unwrap()) as usize;
                let name_bytes = &buf[off + 16..(off + 16 + len).min(n)];
                off += 16 + len;
                if mask & IN_ISDIR == 0 {
                    continue;
                }
                let end = name_bytes
                    .iter()
                    .position(|b| *b == 0)
                    .unwrap_or(name_bytes.len());
                let Ok(name) = std::str::from_utf8(&name_bytes[..end]) else {
                    continue;
                };
                let name = name.to_string();
                if name.is_empty() || name.starts_with('.') {
                    continue;
                }
                if mask & (IN_CREATE | IN_MOVED_TO) != 0 {
                    self.queue_change(&name, true);
                } else if mask & (IN_DELETE | IN_MOVED_FROM) != 0 {
                    self.queue_change(&name, false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_hook_launcher_falls_back_only_if_absent() {
        let path = "/etc/hotplug.d/iface/00-netstate";
        for (error, expected) in [
            (None, 1),
            (Some(std::io::ErrorKind::NotFound), 2),
            (Some(std::io::ErrorKind::PermissionDenied), 1),
        ] {
            let mut n = 0;
            let result = super::spawn_hook(path, |command| {
                n += 1;
                assert_eq!(
                    command.get_program(),
                    if n == 1 {
                        super::NATIVE_LAUNCHER
                    } else {
                        "/bin/sh"
                    },
                );
                let expected = if n == 1 {
                    path.to_owned()
                } else {
                    super::legacy_body("/lib/functions.sh", path)
                };
                assert_eq!(
                    command.get_args().last(),
                    Some(std::ffi::OsStr::new(&expected))
                );
                match (n, error) {
                    (1, Some(error)) => Err(error.into()),
                    _ => Ok(()),
                }
            });
            assert_eq!(n, expected);
            assert_eq!(
                result.is_err(),
                error == Some(std::io::ErrorKind::PermissionDenied)
            );
        }
    }

    use super::*;

    #[test]
    fn legacy_hook_keeps_the_callers_script_variable() {
        let dir = std::env::temp_dir().join(format!(
            "procd-hook-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let functions = dir.join("functions.sh");
        std::fs::write(&functions, "loaded=1\n").unwrap();
        let hook = dir.join("it's a hook");
        std::fs::write(
            &hook,
            "printf '%s|%s|%s|%s' \"$script\" \"$#\" \"$0\" \"$loaded\"\n",
        )
        .unwrap();
        let output = Command::new("/bin/sh")
            .arg("-c")
            .arg(legacy_body(
                functions.to_str().unwrap(),
                hook.to_str().unwrap(),
            ))
            .env_clear()
            .env("script", "requested-job")
            .output()
            .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"requested-job|0|/bin/sh|1");
    }

    #[test]
    fn hotplug_job_limits_preserve_order_and_release_after_reap() {
        use owrt_ubus::msg::status;
        let mut dispatch = Dispatch::default();
        let queue = |d: &mut Dispatch, jobs, bytes| {
            d.queue_scripts(
                vec![("HOME".into(), "/".into())],
                ["z".to_owned(), "a".to_owned()].into_iter(),
                100,
                jobs,
                bytes,
            )
        };
        assert_eq!(queue(&mut dispatch, 1, 1024), status::OK);
        let cost = dispatch.jobs[0].retained;
        assert_eq!(dispatch.jobs[0].scripts, ["a", "z"]);
        assert_eq!(dispatch.jobs[0].at, 150);
        assert_eq!(queue(&mut dispatch, 1, 1024), status::UNKNOWN_ERROR);
        assert_eq!(queue(&mut dispatch, 2, cost * 2 - 1), status::UNKNOWN_ERROR);
        assert_eq!(
            dispatch.queue_scripts(vec![], std::iter::empty(), 200, 1, 0),
            status::OK
        );
        assert_eq!(dispatch.jobs.len(), 1);
        dispatch.jobs[0].next = 2;
        dispatch.jobs[0].child = Some(42);
        dispatch.retire_finished();
        assert_eq!(queue(&mut dispatch, 1, cost), status::UNKNOWN_ERROR);
        assert!(dispatch.reaped(42, 300));
        dispatch.retire_finished();
        assert_eq!(queue(&mut dispatch, 1, cost), status::OK);
    }

    #[test]
    fn env_names_follow_the_c_validator() {
        assert!(valid_env_name("FOO"));
        assert!(valid_env_name("_x9"));
        assert!(!valid_env_name("9FOO"), "no leading digit");
        assert!(!valid_env_name("FO-O"));
        assert!(!valid_env_name(""));
    }

    #[test]
    fn environment_merge_preserves_os_bytes_and_parent_precedence() {
        use owrt_ubus::blob::BlobBuf;
        use std::os::unix::ffi::OsStringExt;

        let mut inherited = vec![
            (
                OsString::from_vec(b"RAW_\xff".to_vec()),
                OsString::from_vec(b"\xfevalue".to_vec()),
            ),
            (
                "HOSTNAME".into(),
                OsString::from_vec(b"parent\x80".to_vec()),
            ),
            ("PATH".into(), "/inherited".into()),
            ("LD_PRELOAD".into(), "/inherited.so".into()),
        ];
        let mut request = BlobBuf::new();
        let env = request.msg_open_array("env");
        for entry in [
            "HOSTNAME=caller",
            "DNSMASQ_LEASE_EXPIRES=first",
            "DNSMASQ_LEASE_EXPIRES=second",
            "PATH=/caller",
            "LD_PRELOAD=/caller.so",
            "9BAD=value",
            "MISSING_EQUALS",
            "ACTION=add",
            "COMMENT=metadata",
            "ASYNC=1",
        ] {
            request.msg_string("", entry);
        }
        request.msg_close(env);
        let field = owrt_ubus::blob::fields(request.payload()).next().unwrap();
        assert_eq!(merge_environment(field, &mut inherited), Ok(()));
        assert_eq!(
            inherited,
            vec![
                (
                    OsString::from_vec(b"RAW_\xff".to_vec()),
                    OsString::from_vec(b"\xfevalue".to_vec())
                ),
                (
                    "HOSTNAME".into(),
                    OsString::from_vec(b"parent\x80".to_vec())
                ),
                ("PATH".into(), "/inherited".into()),
                ("LD_PRELOAD".into(), "/inherited.so".into()),
                ("DNSMASQ_LEASE_EXPIRES".into(), "first".into()),
                ("ACTION".into(), "add".into()),
            ]
        );
    }

    #[test]
    fn hotplug_call_rejects_mixed_array_before_using_ordinary_fields() {
        use owrt_ubus::{blob::BlobBuf, msg::status};
        let mut request = BlobBuf::new();
        let env = request.msg_open_array("env");
        request.msg_string("", "ACTION=add");
        request.msg_u32("", 1);
        request.msg_close(env);
        let field = owrt_ubus::blob::fields(request.payload()).next().unwrap();
        let mut inherited = Vec::new();
        assert_eq!(
            merge_environment(field, &mut inherited),
            Err(status::INVALID_ARGUMENT)
        );
        assert!(inherited.is_empty());
        assert_eq!(
            Dispatch::default().call("owrt-qa-no-such-daemon", request.payload(), 0),
            status::INVALID_ARGUMENT
        );
    }

    #[test]
    fn synchronous_caller_is_rejected_even_when_parent_async_value_wins() {
        use owrt_ubus::blob::BlobBuf;
        let mut request = BlobBuf::new();
        let env = request.msg_open_array("env");
        request.msg_string("", "ASYNC=0");
        request.msg_close(env);
        let field = owrt_ubus::blob::fields(request.payload()).next().unwrap();
        let mut inherited = vec![("ASYNC".into(), "1".into())];
        assert_eq!(
            merge_environment(field, &mut inherited),
            Err(owrt_ubus::msg::status::NOT_SUPPORTED)
        );
        assert_eq!(
            inherited,
            vec![(OsString::from("ASYNC"), OsString::from("1"))]
        );
    }

    #[cfg(target_os = "linux")]
    mod recovery {
        use super::*;
        use owrt_ubus::{
            blob::BlobBuf,
            conn::Connection,
            msg::{attr, ty, Header},
        };
        use std::io::{Read, Write};
        use std::os::unix::{
            net::{UnixListener, UnixStream},
            process::ExitStatusExt,
        };
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        fn peer(
            mut stream: UnixStream,
            calls: Arc<Mutex<Vec<String>>>,
            delay: u64,
            mut fail: bool,
        ) {
            stream
                .write_all(&[0, ty::HELLO, 0, 0, 0, 0, 4, 0, 0, 0, 0, 4])
                .unwrap();
            let mut id = 2000;
            loop {
                let mut head = [0; 12];
                if stream.read_exact(&mut head).is_err() {
                    return;
                }
                let header = Header::decode(head[..8].try_into().unwrap()).unwrap();
                let len = (u32::from_be_bytes(head[8..].try_into().unwrap()) & 0xffffff) as usize;
                let mut body = vec![0; len - 4];
                stream.read_exact(&mut body).unwrap();
                let attrs: Vec<_> = owrt_ubus::blob::iter(&body).collect();
                let label = if header.ty == ty::ADD_OBJECT {
                    attrs
                        .iter()
                        .find(|a| a.id == attr::OBJPATH)
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_owned()
                } else {
                    assert_eq!(header.ty, ty::REMOVE_OBJECT);
                    "remove".to_owned()
                };
                calls.lock().unwrap().push(label);
                std::thread::sleep(Duration::from_millis(delay));
                let mut status = BlobBuf::new();
                if fail {
                    fail = false;
                    status.put_u32(attr::STATUS, owrt_ubus::msg::status::UNKNOWN_ERROR as u32);
                } else {
                    let mut data = BlobBuf::new();
                    id += 1;
                    data.put_u32(attr::OBJID, id);
                    stream
                        .write_all(
                            &Header {
                                ty: ty::DATA,
                                seq: header.seq,
                                peer: header.peer,
                            }
                            .encode(),
                        )
                        .unwrap();
                    stream.write_all(data.as_bytes()).unwrap();
                    status.put_u32(attr::STATUS, 0);
                }
                stream
                    .write_all(
                        &Header {
                            ty: ty::STATUS,
                            seq: header.seq,
                            peer: header.peer,
                        }
                        .encode(),
                    )
                    .unwrap();
                stream.write_all(status.as_bytes()).unwrap();
            }
        }

        fn connection(
            label: &str,
            delay: u64,
            fail: bool,
        ) -> (
            Connection,
            Arc<Mutex<Vec<String>>>,
            std::thread::JoinHandle<()>,
        ) {
            let path = format!("/tmp/procd-dispatch-{label}-{}.sock", std::process::id());
            let listener = UnixListener::bind(&path).unwrap();
            let calls = Arc::new(Mutex::new(Vec::new()));
            let peer_calls = Arc::clone(&calls);
            let worker = std::thread::spawn(move || {
                peer(listener.accept().unwrap().0, peer_calls, delay, fail)
            });
            let conn = Connection::connect(Some(&path)).unwrap();
            std::fs::remove_file(path).unwrap();
            (conn, calls, worker)
        }

        #[test]
        fn slow_directory_batch_yields_to_owned_child_deadline_and_registers_every_object() {
            // Watch a private temporary directory, never host /etc/hotplug.d.
            let path = format!("/tmp/procd-dispatch-dirs-{}", std::process::id());
            std::fs::create_dir(&path).unwrap();
            use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
            let fd = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).unwrap();
            inotify::add_watch(&fd, &path, WatchFlags::CREATE | WatchFlags::DELETE).unwrap();
            let mut d = Dispatch {
                inotify: Some(fd),
                ..Default::default()
            };
            for n in 0..6 {
                std::fs::create_dir(format!("{path}/test{n}")).unwrap();
            }
            let (conn, calls, worker) = connection("slow", 350, false);
            let mut p = crate::watch_tests::supervisor(conn);
            let mut child = Command::new("/bin/sleep").arg("10").spawn().unwrap();
            let mut instance = crate::Instance::new("directory-child");
            instance.state = crate::Run::Deleting(rustix::process::Pid::from_child(&child));
            instance.deadline = Some(p.now_ms() + 50);
            let mut service = crate::Service::new("directory-service");
            service.instances.insert(instance.name.clone(), instance);
            p.services.insert(service.name.clone(), service);
            let start = Instant::now();
            let mut stopped_at = None;
            while start.elapsed() < Duration::from_secs(6) {
                let now = p.now_ms();
                d.pump(&mut p.conn, now, true);
                p.fire_timeouts();
                if stopped_at.is_none() {
                    if let Some(status) = child.try_wait().unwrap() {
                        assert_eq!(status.signal(), Some(crate::SIGKILL));
                        stopped_at = Some(start.elapsed());
                    }
                }
                if stopped_at.is_some() && d.objects.len() == 6 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if stopped_at.is_none() {
                let _ = child.kill();
            }
            child.wait().unwrap();
            let stopped_at = stopped_at.expect("owned child must be killed");
            eprintln!(
                "directory batch: child stopped at {stopped_at:?}, all objects at {:?}",
                start.elapsed()
            );
            assert_eq!(d.objects.len(), 6);
            assert_eq!(calls.lock().unwrap().len(), 6);
            drop(p);
            worker.join().unwrap();
            drop(d);
            std::fs::remove_dir_all(path).unwrap();
            assert!(
                stopped_at < Duration::from_millis(1400),
                "directory batch starved child: {stopped_at:?}"
            );
        }

        #[test]
        fn failed_registration_retries_and_directory_changes_coalesce_without_dropping_button() {
            let (mut conn, calls, worker) = connection("retry", 0, true);
            let mut d = Dispatch::default();
            d.queue_change("button", true);
            d.queue_change("changing", true);
            d.queue_change("changing", false);
            assert!(d.pump_registration(&mut conn, 0)); // explicit error
            assert!(d.pump_registration(&mut conn, 0)); // cancelled creation, no call
            assert!(!d.pump_registration(&mut conn, 1000));
            // The same deadline calculation drives the main loop before
            // draining pending requests, at poll, and after readable wakes.
            let (scheduler_conn, _, scheduler_peer) = connection("scheduler", 0, false);
            let mut p = crate::watch_tests::supervisor(scheduler_conn);
            p.dispatch = d;
            assert_eq!(p.maintenance_delay_ms(1000, 5000), 1000);
            assert_eq!(
                p.maintenance_delay_ms(2000, 5000),
                0,
                "a due retry must run maintenance even when the bus remains readable"
            );
            d = std::mem::take(&mut p.dispatch);
            drop(p);
            scheduler_peer.join().unwrap();
            for _ in 0..100 {
                d.queue_change("button", true);
            }
            assert_eq!(d.pending.len(), 1);
            assert!(d.pump_registration(&mut conn, 2000));
            d.queue_change("button", false);
            assert!(d.pending.is_empty());
            d.queue_change("changing", true);
            d.pump_registration(&mut conn, 2000);
            d.queue_change("changing", false);
            d.pump_registration(&mut conn, 2000);
            assert_eq!(d.objects.keys().cloned().collect::<Vec<_>>(), ["button"]);
            assert_eq!(
                *calls.lock().unwrap(),
                [
                    "hotplug.button",
                    "hotplug.button",
                    "hotplug.changing",
                    "remove"
                ]
            );
            drop(conn);
            worker.join().unwrap();
        }
    }
}
