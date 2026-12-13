//! Linux adapter. A single owner polls at most one DHCP listener plus the
//! signal pipe. No background workers or callback-side transport decisions.
use super::cli::Config;
use super::client::{self, Host, Listen, Time, Wake};
use super::hook::{Hook, callback};
use super::wire::{self, Frame, Link, PREFIX, RX_MAX, Target, Xid};
use owrt_platform::udhcpc::{self, PacketSocket};
use owrt_platform::unix::{self, PollFd};
use rustix::net::{self, AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType};
use rustix::rand::{GetRandomFlags, getrandom};
use rustix::time::{ClockId, clock_gettime};
use std::ffi::{CStr, CString};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

struct PidFile {
    path: PathBuf,
    id: Option<(u64, u64)>,
}

impl PidFile {
    fn write(&mut self) -> io::Result<()> {
        // Check the opened file before truncating; never wait for a FIFO.
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o666)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(&self.path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        file.set_len(0)?;
        self.id = Some((meta.dev(), meta.ino()));
        writeln!(file, "{}", std::process::id())
    }
}
impl Drop for PidFile {
    fn drop(&mut self) {
        // A successor may already have rewritten the same inode. Verify
        // both the directory entry and our bounded record on normal exit.
        let Some(id) = self.id else { return };
        let expected = format!("{}\n", std::process::id());
        let mut contents = [0; 16]; // decimal u32 plus newline
        if let Ok(mut file) = OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(&self.path)
            && let Ok(meta) = file.metadata()
            && meta.is_file()
            && id == (meta.dev(), meta.ino())
            && file
                .read(&mut contents)
                .is_ok_and(|n| &contents[..n] == expected.as_bytes())
            && fs::symlink_metadata(&self.path)
                .is_ok_and(|m| (m.dev(), m.ino()) == id && m.len() == expected.len() as u64)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

enum Listener {
    Off,
    Packet(Link, PacketSocket),
    Udp(Link, OwnedFd),
}

impl Listener {
    fn fd(&self) -> RawFd {
        match self {
            Self::Off => -1,
            Self::Packet(_, fd) => fd.as_fd().as_raw_fd(),
            Self::Udp(_, fd) => fd.as_raw_fd(),
        }
    }

    fn receive(&self, buf: &mut [u8; RX_MAX]) -> io::Result<Wake> {
        match self {
            Self::Off => Ok(Wake::Ignored),
            Self::Packet(_, fd) => {
                let (count, pending) = fd.receive(buf)?;
                let Some(payload) = wire::strip_udp(&buf[..count], pending) else {
                    return Ok(Wake::Ignored);
                };
                let n = payload.len();
                buf.copy_within(PREFIX..PREFIX + n, 0);
                Ok(Wake::Datagram(n))
            }
            Self::Udp(_, fd) => {
                let (n, full) = net::recv(fd, &mut buf[..RX_MAX - PREFIX], RecvFlags::TRUNC)?;
                Ok(if n == full {
                    Wake::Datagram(n)
                } else {
                    Wake::Ignored
                })
            }
        }
    }
}

fn datagram() -> io::Result<OwnedFd> {
    Ok(net::socket_with(
        AddressFamily::INET,
        SocketType::DGRAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?)
}

fn udp(device: &CStr, source: Ipv4Addr) -> io::Result<OwnedFd> {
    let fd = datagram()?;
    net::sockopt::set_socket_reuseaddr(&fd, true)?;
    if source.is_unspecified() {
        net::sockopt::set_socket_broadcast(&fd, true)?;
    }
    udhcpc::bind_device(&fd, device)?;
    net::bind(&fd, &SocketAddrV4::new(source, 68))?;
    Ok(fd)
}

struct Linux {
    signals: RawFd,
    query: OwnedFd,
    interface: String,
    device: CString,
    listener: Listener,
    script: PathBuf,
    pid: Option<PidFile>,
    syslog: bool,
    detach: fn() -> io::Result<()>,
}

impl Linux {
    fn write_pid(&mut self) {
        if let Some(pid) = &mut self.pid
            && let Err(e) = pid.write()
        {
            self.log(true, format_args!("pidfile: {e}"));
        }
    }
}

pub(super) fn run(cfg: Config, detach: fn() -> io::Result<()>) -> io::Result<u8> {
    let name = cfg
        .interface
        .rsplit_once(':')
        .map_or(cfg.interface.as_str(), |(s, _)| s);
    let mut host = Linux {
        signals: udhcpc::signals()?,
        query: datagram()?,
        interface: cfg.interface.clone(),
        device: CString::new(name)?,
        listener: Listener::Off,
        script: cfg.script.clone(),
        pid: cfg.pidfile.clone().map(|path| PidFile { path, id: None }),
        syslog: cfg.syslog,
        detach,
    };
    let link = host.link()?;
    if host.syslog {
        udhcpc::open_log();
    }
    host.write_pid();
    client::drive(cfg, &mut host, link)
}

impl Host for Linux {
    fn now(&self) -> Time {
        let now = clock_gettime(ClockId::Monotonic);
        Time(now.tv_sec as u64 * 1000 + now.tv_nsec as u64 / 1_000_000)
    }

    fn link(&self) -> io::Result<Link> {
        let name = self
            .device
            .to_str()
            .map_err(|_| io::ErrorKind::InvalidInput)?;
        let index = net::netdevice::name_to_index(&self.query, name)?;
        let info = owrt_platform::netifd::interface_query(&self.query, name, 0x8927)?;
        let mut mac = [0; 6];
        mac.copy_from_slice(&info[18..24]);
        Ok(Link { index, mac })
    }

    fn xid(&mut self) -> io::Result<Xid> {
        let mut xid = [0u8; 4];
        let mut tail = &mut xid[..];
        while !tail.is_empty() {
            match getrandom(&mut *tail, GetRandomFlags::empty()) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => tail = &mut tail[n..],
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(Xid(xid))
    }

    fn listen(&mut self, how: Listen, link: Link) -> io::Result<()> {
        match (&self.listener, how) {
            (Listener::Packet(old, _), Listen::Packet) | (Listener::Udp(old, _), Listen::Udp)
                if *old == link =>
            {
                return Ok(());
            }
            _ => (),
        }
        self.listener = Listener::Off;
        self.listener = match how {
            Listen::None => Listener::Off,
            Listen::Packet => Listener::Packet(link, PacketSocket::open(link.index)?),
            Listen::Udp => Listener::Udp(link, udp(&self.device, Ipv4Addr::UNSPECIFIED)?),
        };
        Ok(())
    }

    fn send(&mut self, frame: &Frame, link: Link) -> io::Result<()> {
        match frame.target {
            Target::Broadcast => match &self.listener {
                Listener::Packet(old, fd) if *old == link => fd.broadcast(frame.bytes()),
                _ => PacketSocket::open(link.index)?.broadcast(frame.bytes()),
            },
            Target::Unicast(addr, server) => {
                // Keep the receiver distinct; close the source-bound socket
                // immediately after sending, as on the pinned image.
                let fd = udp(&self.device, addr.ip())?;
                net::connect(&fd, &SocketAddrV4::new(server.0, 67))?;
                let count = net::send(&fd, frame.bytes(), SendFlags::empty())?;
                if count != frame.bytes().len() {
                    return Err(io::ErrorKind::WriteZero.into());
                }
                Ok(())
            }
        }
    }

    fn wait(&mut self, millis: Option<u64>, buffer: &mut [u8; RX_MAX]) -> io::Result<Wake> {
        if udhcpc::stopping() {
            return Ok(Wake::Stop);
        }
        let mut fds = [self.signals, self.listener.fd()].map(|fd| PollFd {
            fd,
            events: 1,
            revents: 0,
        });
        let ms = millis.map_or(-1, |t| i32::try_from(t).unwrap_or(i32::MAX));
        let n = unix::poll_once(&mut fds, ms)?;
        if udhcpc::stopping() {
            return Ok(Wake::Stop);
        }
        if n == 0 {
            return Ok(Wake::Timeout);
        }
        if fds[0].revents != 0 {
            let mut sig = [0];
            if unix::read_fd(self.signals, &mut sig)? != 1 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            return Ok(match sig[0] {
                10 => Wake::Renew,
                12 => Wake::Release,
                15 => Wake::Stop,
                _ => Wake::Ignored,
            });
        }
        match self.listener.receive(buffer) {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(Wake::Ignored)
            }
            Err(e) => Ok(Wake::ReadError(e)),
            ok => ok,
        }
    }

    fn run(&mut self, hook: Hook<'_>) {
        // Honor arbitrary -s programs and inherited per-interface context.
        // An unsuccessful callback cannot un-do earlier observer effects;
        // never replay it or issue a second notify_proto on our own.
        if let Err(e) = callback(&self.script, &self.interface, hook).status() {
            self.log(
                true,
                format_args!("can't execute '{}': {e}", self.script.display()),
            );
        }
    }

    fn detach(&mut self) -> io::Result<()> {
        (self.detach)()?;
        self.write_pid();
        Ok(())
    }

    fn log(&self, _error: bool, message: fmt::Arguments<'_>) {
        // The target has FEATURE_SYSLOG_INFO=n; info maps to the
        // regular diagnostic path (stderr, LOG_ERR) as well.
        let _ = writeln!(io::stderr(), "udhcpc: {message}");
        if self.syslog
            && let Ok(text) = CString::new(message.to_string())
        {
            owrt_platform::netifd::log(3, &text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PidFile, fs};
    use crate::app::fixtures::temp;
    use std::os::unix::fs::symlink;

    #[test]
    fn pidfile_cleanup_only_removes_our_own_record() {
        let dir = temp("pid");
        let path = dir.join("udhcpc.pid");
        let other = dir.join("other");
        let pid = || PidFile {
            path: path.clone(),
            id: None,
        };
        {
            let mut first = pid();
            first.write().unwrap();
            first.write().unwrap();
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                format!("{}\n", std::process::id())
            );
        }
        assert!(!path.exists());
        {
            let mut first = pid();
            first.write().unwrap();
            fs::write(&other, "different inode").unwrap();
            fs::rename(&other, &path).unwrap();
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "different inode");
        {
            let mut first = pid();
            first.write().unwrap();
            fs::write(&path, "successor\n").unwrap();
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "successor\n");
        fs::rename(&path, &other).unwrap();
        symlink(&other, &path).unwrap();
        assert!(pid().write().is_err());
        assert_eq!(fs::read_to_string(&other).unwrap(), "successor\n");
        fs::remove_dir_all(dir).unwrap();
    }
}
