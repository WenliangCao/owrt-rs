//! OpenWrt DHCPv6 and router-discovery client.
#![forbid(unsafe_code)]
mod bus;
mod client;
mod config;
mod encode;
mod event;
mod hooks;
mod lease;
mod link;
mod ra;
mod receive;
mod runtime;
mod timer;
mod wire;

use config::Config;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixDatagram;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};

impl Config {
    fn log(&self, level: u8, text: std::fmt::Arguments<'_>) {
        if level > self.level {
            return;
        }
        if self.daemon {
            if let Ok(sock) = UnixDatagram::unbound()
                && sock.set_nonblocking(true).is_ok()
            {
                let line = format!("<{}>odhcp6c[{}]: {text}", 24 + level, std::process::id());
                let _ = sock.send_to(line.as_bytes(), "/dev/log");
            }
        } else {
            let _ = writeln!(io::stderr().lock(), "{text}");
        }
    }
}
struct Pidfile {
    path: String,
    device: u64,
    inode: u64,
}
impl Pidfile {
    fn create(path: String) -> io::Result<Self> {
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o644)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(&path)?;
        let stat = f.metadata()?;
        if !stat.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        writeln!(f, "{}", std::process::id())?;
        Ok(Self {
            path,
            device: stat.dev(),
            inode: stat.ino(),
        })
    }
}
impl Drop for Pidfile {
    fn drop(&mut self) {
        if let Ok(s) = fs::symlink_metadata(&self.path)
            && s.dev() == self.device
            && s.ino() == self.inode
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}
fn daemonize() -> io::Result<bool> {
    // Re-exec rather than continuing arbitrary Rust after a libc fork.
    // The marker is argv[0], not process-wide environment copied to hooks.
    const CHILD: &str = "odhcp6c (daemon)";
    if std::env::args_os().next().is_some_and(|s| s == CHILD) {
        rustix::process::setsid()?;
        return Ok(false);
    }
    Command::new(std::env::current_exe()?)
        .arg0(CHILD)
        .args(std::env::args_os().skip(1))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .current_dir("/")
        .spawn()?;
    Ok(true)
}
fn main() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        .map(|s| s.into_string())
        .collect::<Result<Vec<_>, _>>();
    let Some(c) = args.ok().and_then(Config::parse) else {
        let _ = io::stderr()
            .lock()
            .write_all(concat!(include_str!("usage.txt"), "\n").as_bytes());
        return ExitCode::FAILURE;
    };
    let _pidfile = if c.daemon {
        match daemonize() {
            Ok(true) => return ExitCode::SUCCESS,
            Ok(false) => (),
            Err(e) => {
                c.log(3, format_args!("Failed to daemonize: {e}"));
                return ExitCode::from(3);
            }
        }
        let name = c
            .pidfile
            .clone()
            .unwrap_or_else(|| format!("/var/run/odhcp6c.{}.pid", c.device));
        Pidfile::create(name)
            .map_err(|e| c.log(3, format_args!("Failed to write pidfile: {e}")))
            .ok()
    } else {
        None
    };
    match runtime::run(&c) {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, error)) => {
            c.log(3, format_args!("failed on {}: {error}", c.device));
            ExitCode::from(code)
        }
    }
}
