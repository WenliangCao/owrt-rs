//! ubusd-rs: the OpenWrt system message bus.
//!
//! Behaviour is specified by docs/contracts/ubusd.md, which is derived from
//! the pinned ubus 24864e78 source. Single-threaded readiness loop (epoll on
//! Linux, as uloop gives the C daemon), with no async runtime.
//!
//! Fixed signal handlers and libc ABI operations live in owrt-platform.

#![forbid(unsafe_code)]
#![deny(clippy::undocumented_unsafe_blocks)]
#![deny(unsafe_op_in_unsafe_fn)]

mod acl;
mod client;
mod obj;
mod server;
mod sys;

use owrt_platform::ubusd_signals;
use owrt_ubus::sys as bus_sys;
use server::Server;
use std::io::Write;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::time::{Duration, Instant};

/// Identifies this binary in a running process, which matters when it is
/// installed at the same path as the daemon it replaces.
pub const BUILD_ID: &str = "ubusd-rs (owrt-control-plane-rs)";

const DEFAULT_SOCKET: &str = "/var/run/ubus/ubus.sock";
const DEFAULT_ACL_DIR: &str = "/usr/share/acl.d";

fn usage(program: &str) -> ! {
    let _ = writeln!(std::io::stderr(), "{BUILD_ID}");
    let _ = writeln!(
        std::io::stderr(),
        "Usage: {program} [<options>]\n\
         Options: \n\
         \x20 -A <path>:\t\tSet the path to ACL files\n\
         \x20 -s <socket>:\t\tSet the unix domain socket to listen on\n"
    );
    std::process::exit(1);
}

fn main() {
    let mut socket = DEFAULT_SOCKET.to_owned();
    let mut acl_dir = DEFAULT_ACL_DIR.to_owned();
    let args: Vec<String> = std::env::args().collect();
    let program = args
        .first()
        .cloned()
        .unwrap_or_else(|| "ubusd-rs".to_owned());
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-s" if i + 1 < args.len() => {
                socket = args[i + 1].clone();
                i += 2;
            }
            "-A" if i + 1 < args.len() => {
                acl_dir = args[i + 1].clone();
                i += 2;
            }
            _ => usage(&program),
        }
    }

    // keep BUILD_ID in the binary even when usage() is never reached
    if std::env::var_os("UBUSD_RS_VERSION").is_some() {
        let _ = writeln!(std::io::stdout(), "{BUILD_ID}");
        return;
    }
    if let Err(e) = run(&socket, &acl_dir) {
        eprintln!("ubusd-rs: {e}");
        std::process::exit(1);
    }
}

fn run(socket: &str, acl_dir: &str) -> std::io::Result<()> {
    // A dead peer must not kill the daemon; every write reports EPIPE instead.
    bus_sys::ignore_signal(bus_sys::SIGPIPE);

    let wake_reader = ubusd_signals::install()?;

    let listener = sys::listen_unix(socket)?;
    let mut server = Server::new(acl_dir.to_owned())?;
    server.load_acl();

    let result = event_loop(&mut server, &listener, wake_reader);
    sys::remove_file(socket);
    result
}

/// Tokens for the two descriptors that are not clients; client tokens are
/// their ids, which the registry keeps below `u32::MAX`.
const TOKEN_LISTENER: u64 = u64::MAX;
const TOKEN_WAKE: u64 = u64::MAX - 1;
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);
const ACCEPT_TRANSIENT_BUDGET: usize = 16;

fn event_loop(server: &mut Server, listener: &OwnedFd, wake_reader: RawFd) -> std::io::Result<()> {
    let mut poller = owrt_ubus::readiness::Poller::new()?;
    poller.add(listener.as_raw_fd(), TOKEN_LISTENER, false)?;
    poller.add(wake_reader, TOKEN_WAKE, false)?;
    let mut ready: Vec<owrt_ubus::readiness::Ready> = Vec::new();
    // Initialized once, outside both the readiness and per-message loops.
    let mut rx = [0u8; client::RX_SIZE];
    // A resource failure removes the level-triggered listener temporarily.
    // Resources may recover without a client disconnect (SCM_RIGHTS fds,
    // system-wide ENFILE, socket memory), so always arm a timed retry.
    let mut listener_retry_at: Option<Instant> = None;

    while !ubusd_signals::stop_requested() {
        let timeout_ms = if let Some(at) = listener_retry_at {
            let now = Instant::now();
            if now >= at {
                match poller.add(listener.as_raw_fd(), TOKEN_LISTENER, false) {
                    Ok(()) => listener_retry_at = None,
                    Err(e) => {
                        eprintln!("ubusd-rs: listener retry failed: {e}");
                        listener_retry_at = Some(now + ACCEPT_RETRY_DELAY);
                    }
                }
            }
            listener_retry_at.map_or(-1, |next| {
                next.saturating_duration_since(now).as_millis().max(1) as i32
            })
        } else {
            -1
        };
        poller.wait(timeout_ms, &mut ready)?;

        // Signals first, as before: a reload or stop decided in this round
        // takes effect before any client is served.
        if ready.iter().any(|r| r.token == TOKEN_WAKE) {
            ubusd_signals::drain();
        }
        if ubusd_signals::take_reload() {
            server.load_acl();
        }
        if ubusd_signals::stop_requested() {
            break;
        }

        for r in &ready {
            match r.token {
                TOKEN_WAKE => {}
                TOKEN_LISTENER => {
                    if r.revents & bus_sys::POLLIN != 0
                        && !accept_all(server, listener, &mut poller)
                    {
                        poller.remove(listener.as_raw_fd())?;
                        listener_retry_at = Some(Instant::now() + ACCEPT_RETRY_DELAY);
                    }
                }
                token => {
                    let id = token as u32;
                    // A client removed earlier in this round can still have
                    // an entry here; its id is gone from the table.
                    if !server.clients.contains_key(&id) {
                        continue;
                    }
                    if service_client(server, id, r.revents, &mut rx) {
                        sync_write_interest(server, &mut poller, id);
                    } else {
                        disconnect(server, &mut poller, id);
                        // A descriptor is free again: resume accepting.
                        if listener_retry_at.is_some() {
                            listener_retry_at = Some(Instant::now());
                        }
                    }
                }
            }
        }
        // Relays and events write to clients other than the one being served;
        // bring their output interest in line with what is queued for them.
        drain_touched(server, |server, id| {
            sync_write_interest(server, &mut poller, id)
        });
    }
    Ok(())
}

fn drain_touched(server: &mut Server, mut sync: impl FnMut(&mut Server, u32)) {
    // Removing a client can itself notify its subscribers. Process those
    // writes in order before the next (possibly unbounded) readiness wait.
    let mut cursor = 0;
    while let Some(&id) = server.touched.get(cursor) {
        cursor += 1;
        sync(server, id);
    }
    server.touched.clear();
}

/// Ask for output readiness exactly while the client has queued output, the
/// way the C daemon adds and drops ULOOP_WRITE around a blocked write.
fn sync_write_interest(server: &mut Server, poller: &mut owrt_ubus::readiness::Poller, id: u32) {
    if update_interest(server, id, |fd, read, write| {
        poller.set_interest(fd, u64::from(id), read, write)
    })
    .is_err()
    {
        // A missing write edge can strand queued output forever, and an
        // unwanted one can spin. As on failed add, retire just this peer.
        disconnect(server, poller, id);
    }
}

fn update_interest(
    server: &mut Server,
    id: u32,
    mut set: impl FnMut(RawFd, bool, bool) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let Some(c) = server.clients.get_mut(&id) else {
        return Ok(());
    };
    let want = !c.tx_empty();
    let read = !c.eof;
    if want != c.out_registered || read != c.in_registered {
        // Retry one interruption inline; repeated failures must also yield.
        match set(c.fd(), read, want) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                set(c.fd(), read, want)?
            }
            result => result?,
        }
        c.out_registered = want;
        c.in_registered = read;
    }
    Ok(())
}

fn disconnect(server: &mut Server, poller: &mut owrt_ubus::readiness::Poller, id: u32) {
    if let Some(c) = server.clients.get(&id) {
        let _ = poller.remove(c.fd());
    }
    server.remove_client(id);
}

/// Accept everything queued. EINTR/ECONNABORTED retry as in the C daemon,
/// with a budget so repeated transient errors cannot monopolize the loop.
/// Other errors (including EMFILE/ENFILE) or exhausted retries return false:
/// the caller parks the level-triggered listener and retries after a delay.
fn accept_all(
    server: &mut Server,
    listener: &OwnedFd,
    poller: &mut owrt_ubus::readiness::Poller,
) -> bool {
    let mut transient_errors = 0;
    loop {
        match sys::accept(listener) {
            Ok(Some(sock)) => match server.add_client(sock) {
                Ok(id) => {
                    let Some(c) = server.clients.get_mut(&id) else {
                        continue;
                    };
                    // HELLO was just queued or written; register with the
                    // interest that matches.
                    let write = !c.tx_empty();
                    if poller.add(c.fd(), u64::from(id), write).is_ok() {
                        c.out_registered = write;
                    } else {
                        server.remove_client(id);
                    }
                }
                Err(e) => eprintln!("ubusd-rs: rejecting connection: {e}"),
            },
            Ok(None) => return true,
            Err(e) => {
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::Interrupted | std::io::ErrorKind::ConnectionAborted
                ) {
                    transient_errors += 1;
                    if transient_errors < ACCEPT_TRANSIENT_BUDGET {
                        continue;
                    }
                }
                eprintln!("ubusd-rs: accept failed: {e}");
                return false;
            }
        }
    }
}

/// Drive one connection for this poll round. Returns false to disconnect it.
fn service_client(
    server: &mut Server,
    id: u32,
    revents: i16,
    rx: &mut [u8; client::RX_SIZE],
) -> bool {
    if revents & (bus_sys::POLLERR) != 0 {
        return false;
    }

    if revents & bus_sys::POLLOUT != 0 {
        let Some(c) = server.clients.get_mut(&id) else {
            return false;
        };
        if !c.flush() {
            return false;
        }
        if c.tx_empty() && !server.process_cmd_queue(id) {
            return false;
        }
        if server
            .clients
            .get(&id)
            .is_some_and(|c| c.eof && c.tx_empty())
        {
            return false;
        }
    }

    if revents & (bus_sys::POLLIN | bus_sys::POLLHUP) != 0 {
        let Some(mut c) = server.clients.get_mut(&id) else {
            return false;
        };
        c.begin_read(rx);
        loop {
            match c.read_message(rx) {
                Ok(Some(msg)) => {
                    if !server.receive(id, msg) {
                        return false;
                    }
                    // Dispatch can change the client table. Reacquire only
                    // here; the first read and end_read already have a borrow.
                    c = match server.clients.get_mut(&id) {
                        Some(c) => c,
                        None => return false,
                    };
                }
                Ok(None) => {
                    c.end_read(rx);
                    // Hold a half-closed connection open only while there is
                    // still queued output for it.
                    if c.eof && c.tx_empty() {
                        return false;
                    }
                    return true;
                }
                Err(_) => return false,
            }
        }
    }
    true
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use std::io::ErrorKind;

    #[test]
    fn failed_interest_update_never_claims_registration() {
        let mut server = Server::new(String::new()).unwrap();
        // Descriptor identity only. No listener, socket, registration or I/O.
        let (reader, _writer) = rustix::pipe::pipe().unwrap();
        let fd = reader.as_raw_fd();
        let mut peer =
            client::Client::new(reader, sys::Ucred::default(), String::new(), String::new());
        peer.out_registered = true;
        server.clients.insert(7, Box::new(peer));
        for (error, expected) in [(ErrorKind::NotFound, 1), (ErrorKind::Interrupted, 2)] {
            let mut attempts = 0;
            let failure = update_interest(&mut server, 7, |raw, read, write| {
                assert_eq!((raw, read, write), (fd, true, false));
                attempts += 1;
                Err(error.into())
            });
            assert_eq!(failure.unwrap_err().kind(), error);
            assert_eq!(attempts, expected);
            assert!(server.clients[&7].out_registered);
        }
        let mut attempts = 0;
        update_interest(&mut server, 7, |_, _, _| {
            attempts += 1;
            if attempts == 1 {
                Err(ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }
        })
        .unwrap();
        assert_eq!(attempts, 2);
        assert!(!server.clients[&7].out_registered);
        for id in [7, 42] {
            update_interest(&mut server, id, |_, _, _| panic!("unchanged or absent")).unwrap();
        }
    }

    #[test]
    fn cleanup_notifications_are_not_lost_before_wait() {
        let mut server = Server::new(String::new()).unwrap();
        server.touched.extend([1, 2, 2]);
        let mut seen = Vec::new();
        drain_touched(&mut server, |server, id| {
            seen.push(id);
            if id == 1 {
                server.touched.push(3);
            } else if id == 3 {
                server.touched.push(4);
            }
        });
        assert_eq!(seen, [1, 2, 2, 3, 4]);
        assert!(server.touched.is_empty());
    }
}
