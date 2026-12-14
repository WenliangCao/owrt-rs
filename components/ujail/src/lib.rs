//! OpenWrt ujail. Only the dedicated startup adapter owns process creation.
#![forbid(unsafe_code)]
mod cgroup;
mod cli;
mod credentials;
mod discover;
mod elf;
mod filesystem;
mod hooks;
mod mount_plan;
mod namespace;
mod network;
mod oci;
mod policy;
mod seccomp;
mod supervisor;
mod wait;
mod worker;

use namespace::Kind;
use owrt_platform::procd::jail::Launcher;
use std::ffi::CString;
use std::time::Duration;
pub use worker::{Worker, worker};

type Result<T> = std::io::Result<T>;
fn bad(message: impl Into<String>) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, message.into())
}

fn admit(launcher: Launcher<Worker>, code: &mut i32) -> Result<i32> {
    let mut args = cli::parse(std::env::args_os().skip(1))?;
    if args.bundle.is_some() && !args.imports.is_empty() {
        *code = 161;
        return Err(bad("OCI supplies process.env"));
    }
    *code = 255;
    if (args.bundle.is_some() || args.console || args.ns.new_ns(Kind::Net)) && args.name.is_none() {
        return Err(bad("a named jail is required"));
    }
    let caps = args
        .caps
        .as_deref()
        .map(|p| credentials::Caps::parse(&policy::read(p)?))
        .transpose()?;
    let filter = args
        .filter
        .as_deref()
        .map(|p| seccomp::Filter::parse(&policy::read(p)?))
        .transpose()?;
    let doc = oci::document(&args).inspect_err(|e| {
        *code = e.raw_os_error().unwrap_or(22);
    })?;
    if doc.is_some() {
        *code = 22;
    }
    let (mut parent, mut child) = oci::prepare(&mut args, doc.as_ref(), caps, filter)?;
    drop(doc);
    *code = 145;
    let mut bus = owrt_ubus::Connection::connect_timeout(None, Duration::from_secs(3))?;
    *code = 1;
    let mut net = None;
    if let Some(name) = &args.name {
        rustix::thread::set_name(&CString::new(name.as_bytes())?)?;
        if args.ns.new_ns(Kind::Net) {
            net = Some(network::Network::prepare(name, child.root.as_mut())?);
        }
        if args.console {
            network::console(
                &mut bus,
                name,
                child
                    .root
                    .as_mut()
                    .ok_or_else(|| bad("console needs mount namespace"))?,
            )?;
        }
    }
    if args.debug > 0 {
        eprintln!("jail: {:?}, {} argv entries", args.ns, child.argv.len());
    }
    let runtime = supervisor::Runtime::new(bus, &mut parent, net, args.timeout)?;
    let input = Worker {
        process: child,
        user_ns: args.ns.contains(Kind::User),
        cgroup_ns: args.ns.new_ns(Kind::Cgroup),
        hostname: args.hostname.take(),
        mount_root: None,
        no_new_privs: args.no_new_privs,
    };
    runtime.run(launcher, input, args, parent)
}

pub fn run(launcher: Launcher<Worker>) -> i32 {
    rustix::process::umask(rustix::fs::Mode::from_bits_retain(0o022));
    let mut code = 1;
    match admit(launcher, &mut code) {
        Ok(status) => status,
        Err(e) => {
            eprintln!("jail: {e}");
            code
        }
    }
}
