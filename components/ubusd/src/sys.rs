//! ubusd's OS adapters. Framing, ACLs, IDs and lifecycle policy remain here;
//! owned syscalls use rustix and raw message snapshots use the shared ABI.
use std::io::{self, IoSlice};
use std::os::fd::{AsFd, OwnedFd, RawFd};

pub type Ucred = owrt_platform::ubusd::Ucred;

/// Only the owned metadata fields consumed by ACL policy, not a foreign ABI.
pub struct Stat {
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
}
pub const S_IFMT: u32 = 0o170000;
pub const S_IFREG: u32 = 0o100000;
pub const S_IWGRP: u32 = 0o020;
pub const S_IWOTH: u32 = 0o002;
pub const S_IXOTH: u32 = 0o001;

/// Generate ID candidates with a thread-local SplitMix64 seeded from RandomState.
/// Reject values below `min` to exclude reserved system IDs. The registry
/// separately retries collisions with live IDs, as C does.
pub fn random_id(min: u32) -> u32 {
    use std::cell::Cell;
    use std::hash::{BuildHasher, RandomState};
    thread_local! {
        static STATE: Cell<u64> = Cell::new(RandomState::new().hash_one(0x9e37_79b9_7f4a_7c15u64));
    }
    STATE.with(|cell| loop {
        let s = cell.get().wrapping_add(0x9e37_79b9_7f4a_7c15);
        cell.set(s);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let v = (z ^ (z >> 31)) as u32;
        if v >= min {
            return v;
        }
    })
}

/// Create the listening socket exactly as ubusd_main.c does: mkdir the parent
/// 0755, unlink a stale socket, bind under umask(0111) so the node is 0666,
/// then listen non-blocking.
pub fn listen_unix(path: &str) -> io::Result<OwnedFd> {
    if let Some(dir) = path.rfind('/').map(|i| &path[..i]) {
        if !dir.is_empty() {
            let _ = rustix::fs::mkdirat(
                rustix::fs::CWD,
                c_prefix(dir),
                rustix::fs::Mode::from_raw_mode(0o755),
            );
        }
    }
    remove_file(path);
    if path.len() >= 108 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket path too long",
        ));
    }
    let address = rustix::net::SocketAddrUnix::new(path)?;
    let socket = rustix::net::socket_with(
        rustix::net::AddressFamily::UNIX,
        rustix::net::SocketType::STREAM,
        rustix::net::SocketFlags::CLOEXEC | rustix::net::SocketFlags::NONBLOCK,
        None,
    )?;
    // This is still single-threaded daemon startup; retain bind's mask scope.
    let previous = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o111));
    let bound = rustix::net::bind(&socket, &address);
    rustix::process::umask(previous);
    bound?;
    rustix::net::listen(&socket, 64)?;
    Ok(socket)
}

fn c_prefix(value: &str) -> &str {
    value.split('\0').next().unwrap_or_default()
}

pub fn remove_file(path: &str) {
    let _ = rustix::fs::unlinkat(
        rustix::fs::CWD,
        c_prefix(path),
        rustix::fs::AtFlags::empty(),
    );
}

/// accept4 with CLOEXEC|NONBLOCK. `Ok(None)` means the backlog is drained.
pub fn accept(fd: impl AsFd) -> io::Result<Option<OwnedFd>> {
    match rustix::net::accept_with(
        fd,
        rustix::net::SocketFlags::CLOEXEC | rustix::net::SocketFlags::NONBLOCK,
    ) {
        Ok(client) => Ok(Some(client)),
        Err(rustix::io::Errno::AGAIN) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn user_id(name: &str) -> Option<u32> {
    owrt_platform::identity::lookup_user(c_prefix(name)).map(|(uid, _)| uid)
}
pub fn group_id(name: &str) -> Option<u32> {
    owrt_platform::identity::lookup_group(c_prefix(name))
}
pub fn stat_of(path: &str) -> Option<Stat> {
    let stat = rustix::fs::stat(c_prefix(path)).ok()?;
    Some(Stat {
        mode: stat.st_mode,
        uid: stat.st_uid,
        gid: stat.st_gid,
    })
}

/// The supplementary groups of `pid`, from /proc/<pid>/status, capped the way
/// ubusd caps them (UBUS_CLIENT_MAX_EXTRA_GID).
pub const MAX_EXTRA_GID: usize = 64;

fn parse_extra_gids(bytes: &[u8]) -> Option<Vec<u32>> {
    let mut pos = 0;
    while pos < bytes.len() {
        let end = bytes[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|i| pos + i);
        let line_end = end.unwrap_or(bytes.len());
        let line = &bytes[pos..line_end];
        if let Some(rest) = line.strip_prefix(b"Groups:") {
            // If we hit buffer end without seeing '\n', fall back to full read.
            end?;
            let mut out = Vec::new();
            let mut i = 0;
            while i < rest.len() && out.len() < MAX_EXTRA_GID {
                while i < rest.len() && rest[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i >= rest.len() {
                    break;
                }
                let start = i;
                while i < rest.len() && !rest[i].is_ascii_whitespace() {
                    i += 1;
                }
                if let Ok(s) = std::str::from_utf8(&rest[start..i]) {
                    if let Ok(gid) = s.parse::<u32>() {
                        out.push(gid);
                    }
                }
            }
            return Some(out);
        }
        pos = match end {
            Some(nl) => nl + 1,
            None => break,
        };
    }
    None
}

pub fn extra_gids(pid: i32) -> Vec<u32> {
    use std::io::Write;
    let mut path_buf = [0u8; 32];
    let mut cursor = &mut path_buf[..];
    if write!(cursor, "/proc/{pid}/status").is_err() {
        return Vec::new();
    }
    let path_len = 32 - cursor.len();
    let Ok(path) = std::str::from_utf8(&path_buf[..path_len]) else {
        return Vec::new();
    };
    let Ok(fd) = rustix::fs::openat(
        rustix::fs::CWD,
        path,
        rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::empty(),
    ) else {
        return Vec::new();
    };
    let mut buf = [0u8; 1024];
    let mut got = 0usize;
    while got < buf.len() {
        match rustix::io::read(&fd, &mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return Vec::new(),
        }
    }
    if let Some(gids) = parse_extra_gids(&buf[..got]) {
        return gids;
    }
    if got < buf.len() {
        return Vec::new();
    }
    let mut full = Vec::with_capacity(2048);
    full.extend_from_slice(&buf[..got]);
    let mut chunk = [0u8; 1024];
    loop {
        match rustix::io::read(&fd, &mut chunk) {
            Ok(0) => break,
            Ok(n) => full.extend_from_slice(&chunk[..n]),
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return Vec::new(),
        }
    }
    parse_extra_gids(&full).unwrap_or_default()
}

/// One sendmsg of `head` then `tail`, attaching `fd` when given. Returns the
/// byte count written, which may be short: the caller resumes at that offset.
pub fn sendmsg_two(sock: RawFd, head: &[u8], tail: &[u8], fd: Option<RawFd>) -> io::Result<usize> {
    let vectors = [IoSlice::new(head), IoSlice::new(tail)];
    let count = if tail.is_empty() { 1 } else { 2 };
    owrt_platform::ipc::send_slices(sock, &vectors[..count], fd, false)
}

/// Submit three byte slices as one stream write, without copying the payload.
pub fn sendmsg_three(sock: RawFd, parts: [&[u8]; 3]) -> io::Result<usize> {
    owrt_platform::ipc::send_slices(sock, &parts.map(IoSlice::new), None, false)
}

/// One recvmsg; caller retains the original short-read/EINTR/backpressure policy.
pub fn recvmsg_fd(
    sock: RawFd,
    buf: &mut [u8],
    want_fd: bool,
) -> io::Result<(usize, Option<OwnedFd>)> {
    owrt_platform::ipc::recv_into(sock, buf, want_fd, false)
}
