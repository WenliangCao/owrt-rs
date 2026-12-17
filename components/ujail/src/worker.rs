//! The launch socket carries only fixed phase tokens. All policy is already
//! owned in the child's private process image. No external fd is inherited by
//! payload exec, no command fallback and no unconfined retry after setup fails.
use crate::{Result, bad, oci::Process};
use owrt_platform::procd::jail::{self, Signals};
use rustix::{
    process::{self, Gid, Signal, Uid},
    thread,
};
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub struct Worker {
    pub(crate) process: Process,
    pub(crate) user_ns: bool,
    pub(crate) cgroup_ns: bool,
    pub(crate) hostname: Option<String>,
    pub(crate) mount_root: Option<File>,
    pub(crate) no_new_privs: bool,
}

fn expect(channel: &mut UnixStream, token: u8) -> Result<()> {
    let mut b = [0u8];
    channel.read_exact(&mut b)?;
    if b[0] != token {
        return Err(bad("incorrect launch sequence"));
    }
    Ok(())
}

fn sysctl(rows: Vec<(String, String)>) -> Result<()> {
    use rustix::fs::{Mode, OFlags, ResolveFlags, openat2};
    if rows.is_empty() {
        return Ok(());
    }
    let dir = File::open("/proc/sys")?;
    for (name, value) in rows {
        let flags = ResolveFlags::NO_SYMLINKS | ResolveFlags::BENEATH | ResolveFlags::NO_XDEV;
        let fd = openat2(
            &dir,
            name,
            OFlags::WRONLY | OFlags::CLOEXEC,
            Mode::empty(),
            flags,
        )?;
        if File::from(fd).write(value.as_bytes())? != value.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
    }
    Ok(())
}
fn executable(argv: &[CString], env: &[CString]) -> Result<CString> {
    let name = argv.first().ok_or_else(|| bad("empty program"))?;
    if name.as_bytes().contains(&b'/') {
        return Ok(name.clone());
    }
    // For env-bearing programs only, match the explicit PATH contract, never
    // search the launcher's unrelated inherited working directory or PATH.
    let path = env
        .iter()
        .find_map(|s| s.as_bytes().strip_prefix(b"PATH="))
        .unwrap_or(b"/bin:/usr/bin:/sbin:/usr/sbin");
    for dir in path.split(|c| *c == b':') {
        if dir.is_empty() {
            continue;
        }
        let mut candidate = dir.to_vec();
        candidate.push(b'/');
        candidate.extend_from_slice(name.as_bytes());
        let candidate = CString::new(candidate)?;
        if rustix::fs::access(candidate.as_c_str(), rustix::fs::Access::EXEC_OK).is_ok() {
            return Ok(candidate);
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

pub fn worker(mut input: Worker, channel: &mut UnixStream, signals: &Signals) -> Result<()> {
    channel.write_all(b"i")?;
    expect(channel, b'O')?;
    if input.cgroup_ns {
        jail::new_cgroup_namespace()?;
    }
    if input.user_ns {
        thread::set_thread_groups(&[])?;
        thread::set_thread_res_gid(Gid::ROOT, Gid::ROOT, Gid::ROOT)?;
        thread::set_thread_res_uid(Uid::ROOT, Uid::ROOT, Uid::ROOT)?;
    }
    if let Some(name) = input.hostname {
        rustix::system::sethostname(name.as_bytes())?;
    }
    sysctl(input.process.sysctl)?;
    if let Some(dir) = input.mount_root.take() {
        if input.process.root.is_some() {
            return Err(bad("cannot replace a joined root"));
        }
        process::fchdir(dir)?;
        process::chroot(".")?;
        process::chdir("/")?;
    }
    let staged = input
        .process
        .root
        .take()
        .map(|root| root.stage())
        .transpose()?;
    input
        .process
        .hooks
        .create_container
        .run(signals, None, &mut Vec::new())?;
    if let Some(root) = staged {
        root.enter()?;
    }
    channel.write_all(b"r")?;
    expect(channel, b'!')?;
    input
        .process
        .hooks
        .start_container
        .run(signals, None, &mut Vec::new())?;
    for (resource, limit) in input.process.limits {
        process::setrlimit(resource, limit)?;
    }
    input
        .process
        .credentials
        .restrict(input.process.caps, input.user_ns, input.no_new_privs)?;
    // Linux clears PDEATHSIG on credential changes. Arm it again, and require
    // an open peer before releasing the executable.
    process::set_parent_process_death_signal(Some(Signal::KILL))?;
    if let Some(cwd) = input.process.cwd {
        process::chdir(cwd)?;
    }
    let path = executable(&input.process.argv, &input.process.env)?;
    let (code, flags) = input
        .process
        .filter
        .as_ref()
        .map_or((&[][..], 0), |f| (f.code.as_slice(), f.flags));
    channel.set_write_timeout(Some(Duration::from_secs(3)))?;
    channel.write_all(b"x")?;
    let attempt = jail::execute(
        channel,
        &path,
        &input.process.argv,
        &input.process.env,
        code,
        flags,
    );
    // Pre-filter errors can use the normal control protocol.
    if attempt.is_err() {
        let _ = channel.write_all(b"e");
    }
    attempt
}
