//! logd-rs: contract C2 compatible replacement for ubox logd.
//!
//! Serves ubus object `log` (methods read/write), ingests /dev/log and
//! /proc/kmsg, keeps logd's ring-buffer retention, streams records to
//! `logread` over a pipe passed with the STATUS reply, and notifies
//! subscribers. Drops privileges to user `logd` after binding sockets.
//!
//! Record text is copied once into a fixed arena. Offset storage and output
//! buffers may grow on demand. Frames are batched once per input round
//! (up to 256 datagrams) before delivery. A writable stream can take the
//! entire batch in one write; a slower one queues the remaining bytes.

#![deny(clippy::undocumented_unsafe_blocks)]
#![deny(unsafe_op_in_unsafe_fn)]
#![forbid(unsafe_code)]

mod frame;
mod ring;

use frame::{frame_len, push_frame, push_reply_header, push_table, table_len, REPLY_HEADER_LEN};
use owrt_ubus::{blob, sys, Connection, Incoming, MsgType, Request};
use ring::{normalize, Ring, LINE_SIZE, SOURCE_KLOG, SOURCE_SYSLOG};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::net::UnixDatagram;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Options {
    log_size: u32,
    ubus_socket: Option<String>,
    log_socket: String,
    kmsg: Option<String>,
    user: Option<String>,
}

/// Ring offsets are stored as u32; reject sizes their representation cannot hold.
fn parse_log_size(value: &str) -> Result<u32, String> {
    let kib: i64 = value.parse().map_err(|_| "-S must be an integer")?;
    let kib = if kib < 1 { 16 } else { kib };
    u32::try_from(kib)
        .ok()
        .and_then(|kib| kib.checked_mul(1024))
        .ok_or_else(|| "-S exceeds the ring's addressable capacity".into())
}

fn parse_args() -> Result<Options, String> {
    let mut options = Options {
        log_size: 16 * 1024,
        ubus_socket: None,
        log_socket: "/dev/log".into(),
        kmsg: Some("/proc/kmsg".into()),
        user: Some("logd".into()),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .ok_or_else(|| format!("{name} requires a value"))
        };
        match arg.as_str() {
            "-S" => {
                options.log_size = parse_log_size(&value("-S")?)?;
            }
            "--ubus-socket" => options.ubus_socket = Some(value("--ubus-socket")?),
            "--log-socket" => options.log_socket = value("--log-socket")?,
            "--kmsg" => {
                let path = value("--kmsg")?;
                options.kmsg = if path == "none" { None } else { Some(path) };
            }
            "--no-drop-privileges" => options.user = None,
            "-h" | "--help" => {
                let _ = writeln!(std::io::stdout(), "usage: logd-rs [-S KiB] [--ubus-socket PATH] [--log-socket PATH] [--kmsg PATH|none] [--no-drop-privileges]");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(options)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// write(2) on a descriptor we keep owning elsewhere.
fn write_fd(fd: impl AsFd, bytes: &[u8]) -> io::Result<usize> {
    Ok(rustix::io::write(fd, bytes)?)
}

/// Kernel buffer of a stream pipe. The default 64 KiB pipe returns EAGAIN
/// after a few hundred frames of backlog and makes a burst cost a write
/// per pipe-full; 256 KiB matches the Unix stream socket R89..R93 used.
/// Pipe pages are allocated only while data sits in them, so this costs
/// nothing at rest. Best effort: a kernel that refuses keeps the default.
const PIPE_CAPACITY: i32 = 256 * 1024;

#[cfg(target_os = "linux")]
fn set_pipe_capacity(fd: impl AsFd, bytes: i32) -> io::Result<()> {
    rustix::pipe::fcntl_setpipe_size(fd, bytes as usize)?;
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn set_pipe_capacity(_fd: impl AsFd, _bytes: i32) -> io::Result<()> {
    Ok(())
}

struct Client {
    fd: OwnedFd,
    /// Queued frames; `pending[sent..]` is still to be written.
    pending: Vec<u8>,
    sent: usize,
    oneshot: bool,
}

// The original ustream write queue is unbounded. Disconnect a lagging
// stream instead of letting it exhaust the daemon.
const MAX_STREAM_PENDING: usize = 1024 * 1024;
const MAX_TOTAL_PENDING: usize = 4 * 1024 * 1024;
const MAX_STREAM_CLIENTS: usize = 64;

/// A complete ring must fit in one bounded history stream. The shortest
/// record uses 36 arena bytes and 96 frame bytes; longer text lowers that
/// ratio. Three times the configured arena covers every possible history.
/// Small rings retain the existing per-stream and aggregate limits.
fn stream_pending_limit(ring_capacity: usize) -> usize {
    ring_capacity.saturating_mul(3).max(MAX_STREAM_PENDING)
}
/// Storage a drained queue or batch keeps for the next burst; anything
/// larger goes back to the allocator so one slow reader does not set the
/// daemon's footprint.
const RETAINED_QUEUE: usize = 64 * 1024;
/// Storage the `read` reply buffer keeps between requests.
const RETAINED_REPLY: usize = 32 * 1024;

impl Client {
    fn queued(&self) -> usize {
        self.pending.len() - self.sent
    }

    fn poll_fd(&self) -> sys::PollFd {
        sys::PollFd {
            fd: self.fd.as_raw_fd(),
            events: if self.queued() == 0 { 0 } else { sys::POLLOUT },
            revents: 0,
        }
    }

    /// Write as much of `bytes` as the pipe takes now; Ok(n) with n < len
    /// means it is full. Err means the reader is gone.
    fn write_direct(&self, bytes: &[u8]) -> io::Result<usize> {
        let mut offset = 0;
        while offset < bytes.len() {
            match write_fd(&self.fd, &bytes[offset..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => offset += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        Ok(offset)
    }

    fn queue(&mut self, bytes: &[u8]) {
        if self.sent > 0 {
            self.pending.drain(..self.sent);
            self.sent = 0;
        }
        self.pending.extend_from_slice(bytes);
    }

    fn release(&mut self) {
        self.sent = 0;
        if self.pending.capacity() > RETAINED_QUEUE {
            self.pending = Vec::new();
        } else {
            self.pending.clear();
        }
    }

    /// Write what we can; Ok(false) when the client must be dropped.
    /// Upstream logd keeps sending new records to a oneshot stream until its
    /// write queue drains (ubox 6f78fa49, log/logd.c).
    fn flush(&mut self) -> bool {
        match self.write_direct(&self.pending[self.sent..]) {
            Ok(n) => {
                self.sent += n;
                if self.sent < self.pending.len() {
                    return true;
                }
                self.release();
                !self.oneshot
            }
            Err(_) => false,
        }
    }

    /// Deliver `bytes`, queueing whatever the pipe does not take now.
    fn send(&mut self, bytes: &[u8]) -> bool {
        if self.queued() == 0 {
            match self.write_direct(bytes) {
                Ok(n) if n == bytes.len() => return !self.oneshot,
                Ok(n) => {
                    self.queue(&bytes[n..]);
                    return true;
                }
                Err(_) => return false,
            }
        }
        self.queue(bytes);
        self.flush()
    }
}

/// Consume a poll snapshot before any input handler can add/remove clients.
/// Each result belongs to the client at the same position at poll time.
fn flush_ready_clients(clients: &mut Vec<Client>, fds: &[sys::PollFd]) {
    debug_assert_eq!(clients.len(), fds.len());
    let mut ready = fds.iter();
    clients.retain_mut(|client| {
        let event = ready.next().expect("one poll result per client");
        debug_assert_eq!(client.fd.as_raw_fd(), event.fd);
        if event.revents & (sys::POLLERR | sys::POLLHUP) != 0 {
            return false;
        }
        event.revents & sys::POLLOUT == 0 || client.flush()
    });
}

/// Deliver one batch of frames to every stream.
fn send_to_clients(clients: &mut Vec<Client>, bytes: &[u8], max_stream_pending: usize) {
    let max_total_pending = MAX_TOTAL_PENDING.max(max_stream_pending);
    let (projected, fits_each) = clients.iter().fold((0, true), |(total, fits), client| {
        let size = client.queued() + bytes.len();
        (total + size, fits && size <= max_stream_pending)
    });
    if projected <= max_total_pending && fits_each {
        clients.retain_mut(|client| client.send(bytes));
        return;
    }
    let mut sent = [0; MAX_STREAM_CLIENTS];
    // Pressure only: first make room with writes that were not ready at
    // poll time. Empty queues can send this batch without using a budget.
    clients.retain_mut(Client::flush);
    let mut index = 0;
    clients.retain_mut(|client| {
        let mut offset = 0;
        if client.queued() == 0 {
            match client.write_direct(bytes) {
                Ok(n) => offset = n,
                Err(_) => return false,
            }
        }
        if client.queued() + bytes.len() - offset > max_stream_pending {
            return false;
        }
        sent[index] = offset;
        index += 1;
        true
    });
    let mut total: usize = clients
        .iter()
        .enumerate()
        .map(|(i, client)| client.queued() + bytes.len() - sent[i])
        .sum();
    // A full global budget belongs to the lagging streams, not an earlier
    // healthy reader. This scan is only needed at the pressure boundary.
    while total > max_total_pending {
        let (index, client) = clients
            .iter()
            .enumerate()
            .max_by_key(|(i, client)| client.queued() + bytes.len() - sent[*i])
            .expect("an over-budget set is nonempty");
        total -= client.queued() + bytes.len() - sent[index];
        sent.copy_within(index + 1..clients.len(), index);
        clients.remove(index);
    }
    let mut index = 0;
    clients.retain_mut(|client| {
        client.queue(&bytes[sent[index]..]);
        index += 1;
        client.flush()
    });
}

const READ_POLICY: [(&str, MsgType); 3] = [
    ("lines", MsgType::Int32),
    ("stream", MsgType::Int8),
    ("oneshot", MsgType::Int8),
];
const WRITE_POLICY: [(&str, MsgType); 1] = [("event", MsgType::String)];

fn register_log(conn: &mut Connection) -> io::Result<u32> {
    conn.set_server_io_timeout(Duration::from_secs(1));
    conn.add_object(
        "log",
        &[("read", &READ_POLICY), ("write", &WRITE_POLICY)],
        5_000,
    )
}

// libubox blobmsg_parse: select the first field with both the requested name
// and type. Wrong types do not occupy a slot; later duplicates cannot replace it.
fn select_fields<'a, const N: usize>(
    data: &'a [u8],
    policy: &[(&str, MsgType); N],
) -> [Option<blob::Field<'a>>; N] {
    let mut result = [None; N];
    for field in blob::fields(data) {
        for (&(name, ty), slot) in policy.iter().zip(&mut result) {
            if slot.is_none() && field.ty == ty as u32 && field.name == name {
                *slot = Some(field);
                break;
            }
        }
    }
    result
}

#[derive(Debug, PartialEq, Eq)]
struct ReadOptions {
    lines: Option<i64>,
    stream: bool,
    oneshot: bool,
}

impl ReadOptions {
    fn parse(data: &[u8]) -> Self {
        let [lines, stream, oneshot] = select_fields(data, &READ_POLICY);
        Self {
            // C stores blobmsg_get_u32 in a signed int.
            lines: lines.and_then(|f| f.as_u32()).map(|v| i64::from(v as i32)),
            stream: stream.and_then(|f| f.as_bool()).unwrap_or(true),
            oneshot: oneshot.and_then(|f| f.as_bool()).unwrap_or(false),
        }
    }
}

fn write_event(data: &[u8]) -> Option<&[u8]> {
    let [event] = select_fields(data, &WRITE_POLICY);
    let bytes = event?.as_bytes()?;
    // Truncate before normalization, including inside a UTF-8 character.
    Some(&bytes[..bytes.len().min(LINE_SIZE - 1)])
}

// A present zero suppresses backlog. An absent lines field asks
// log_list for all records (count zero); negative counts remain signed.
fn history(ring: &Ring, lines: Option<i64>) -> impl Iterator<Item = ring::Record<'_>> + Clone {
    match lines {
        Some(0) => None,
        count => Some(ring.list(count.unwrap_or(0))),
    }
    .into_iter()
    .flatten()
}

// Refuse oversized replies before allocating or serializing their body.
// C lets ubusd drop the connection; we must keep the log object registered
// and fail only this request. The enclosing ubus message needs 16 bytes.
fn encode_reply<'a>(
    out: &mut Vec<u8>,
    records: impl Iterator<Item = ring::Record<'a>> + Clone,
) -> Result<(), usize> {
    let total = REPLY_HEADER_LEN + records.clone().map(|r| table_len(r.size())).sum::<usize>();
    if total > owrt_ubus::msg::MAX_MSGLEN - 16 {
        return Err(total);
    }
    out.clear();
    out.reserve_exact(total);
    push_reply_header(out, total);
    for record in records {
        push_table(out, &record);
    }
    debug_assert_eq!(out.len(), total);
    Ok(())
}

struct Daemon {
    ubus_socket: Option<String>,
    conn: Connection,
    objid: u32,
    ring: Ring,
    max_stream_pending: usize,
    clients: Vec<Client>,
    has_subscribers: bool,
    syslog: UnixDatagram,
    kmsg: Option<File>,
    kmsg_buf: Vec<u8>,
    /// Frames of the current input round, not yet written to the streams.
    batch: Vec<u8>,
    /// Reused `read` reply storage.
    reply: Vec<u8>,
    /// Reused poll set.
    fds: Vec<sys::PollFd>,
    /// Zero-timeout polls left before the loop blocks again (see `drain_syslog`).
    spin: u8,
}

// Keep only an unfinished line across reads. Complete lines in the current
// chunk can go straight to the ring; never rescan a saved prefix for LF.
fn kernel_lines(pending: &mut Vec<u8>, chunk: &[u8], mut emit: impl FnMut(&[u8])) {
    for part in chunk.split_inclusive(|&byte| byte == b'\n') {
        let Some(line) = part.strip_suffix(b"\n") else {
            pending.extend_from_slice(part);
            break;
        };
        if pending.is_empty() {
            emit(line);
        } else {
            pending.extend_from_slice(line);
            emit(pending);
            pending.clear();
        }
    }
}

/// Polls with a zero timeout after a round that found a burst in progress.
/// A producer writing back to back is otherwise met by a daemon that drains
/// faster than it writes and sleeps between datagrams, so every datagram
/// pays a wakeup on both sides; a few cheap polls keep the loop awake for
/// the next one and cost about a microsecond once when a burst ends.
const BURST_SPINS: u8 = 4;

impl Daemon {
    /// Store one input record; its frame joins the batch when anyone listens.
    fn add(&mut self, raw: &[u8], source: u32) {
        let Some((priority, msg)) = normalize(raw, source) else {
            return;
        };
        let record = self.ring.add(msg, priority, source, now_ms());
        if self.clients.is_empty() && !self.has_subscribers {
            return;
        }
        let start = self.batch.len();
        push_frame(&mut self.batch, &record);
        if self.has_subscribers {
            let _ = self
                .conn
                .notify(self.objid, "message", &self.batch[start + 4..]);
        }
        if self.clients.is_empty() {
            self.batch.truncate(start);
        }
    }

    /// Write the round's frames to every stream. Runs before any `read`
    /// request is served, so a new stream's backlog never overlaps them.
    fn flush_batch(&mut self) {
        if self.batch.is_empty() {
            return;
        }
        send_to_clients(&mut self.clients, &self.batch, self.max_stream_pending);
        if self.batch.capacity() > RETAINED_QUEUE {
            self.batch = Vec::new();
        } else {
            self.batch.clear();
        }
    }

    fn handle_read(&mut self, req: &Request) -> io::Result<()> {
        debug_assert!(self.batch.is_empty(), "read served with unsent frames");
        let ReadOptions {
            lines,
            stream,
            oneshot,
        } = ReadOptions::parse(&req.data);
        let history = history(&self.ring, lines);
        if stream {
            if self.clients.len() >= MAX_STREAM_CLIENTS {
                return self
                    .conn
                    .reply_status(req, owrt_ubus::status::NOT_SUPPORTED, None);
            }
            let total: usize = self.clients.iter().map(Client::queued).sum();
            let backlog: usize = history.clone().map(|r| frame_len(r.size())).sum();
            if backlog > self.max_stream_pending
                || total + backlog > MAX_TOTAL_PENDING.max(self.max_stream_pending)
            {
                return self
                    .conn
                    .reply_status(req, owrt_ubus::status::NOT_SUPPORTED, None);
            }
            // A pipe, as in exact C logd (R89..R93 used a Unix stream socket).
            let pair = io::pipe().and_then(|(read_end, write_end)| {
                let (read_end, write_end) = (OwnedFd::from(read_end), OwnedFd::from(write_end));
                sys::set_nonblocking(write_end.as_raw_fd())?;
                let _ = set_pipe_capacity(&write_end, PIPE_CAPACITY);
                Ok((read_end, write_end))
            });
            // C logd fails the request (`pipe()` failed -> handler returns -1)
            // and keeps serving; a local error must never cost us the object.
            let (read_end, write_end) = match pair {
                Ok(pair) => pair,
                Err(error) => {
                    eprintln!("logd-rs: failed to create stream pipe: {error}");
                    return self
                        .conn
                        .reply_status(req, owrt_ubus::status::UNKNOWN_ERROR, None);
                }
            };
            let mut pending = Vec::with_capacity(backlog);
            for record in history {
                push_frame(&mut pending, &record);
            }
            debug_assert_eq!(pending.len(), backlog);
            let mut client = Client {
                fd: write_end,
                pending,
                sent: 0,
                oneshot,
            };
            self.conn
                .reply_status(req, owrt_ubus::status::OK, Some(read_end.as_raw_fd()))?;
            drop(read_end);
            if client.flush() {
                self.clients.push(client);
            }
            return Ok(());
        }
        if let Err(total) = encode_reply(&mut self.reply, history) {
            eprintln!("logd-rs: log read reply of {total} bytes exceeds the ubus message limit");
            return self
                .conn
                .reply_status(req, owrt_ubus::status::INVALID_ARGUMENT, None);
        }
        let result = self
            .conn
            .reply_data_status(req, &self.reply, owrt_ubus::status::OK);
        if self.reply.capacity() > RETAINED_REPLY {
            self.reply = Vec::new();
        }
        result
    }

    fn handle_write(&mut self, req: &Request) -> io::Result<()> {
        if let Some(event) = write_event(&req.data) {
            self.add(event, SOURCE_SYSLOG);
            self.flush_batch();
        }
        self.conn.reply_status(req, owrt_ubus::status::OK, None)
    }

    fn handle_incoming(&mut self, incoming: Incoming) -> io::Result<()> {
        match incoming {
            Incoming::Invoke(req) if req.objid == self.objid => match req.method.as_str() {
                "read" => self.handle_read(&req),
                "write" => self.handle_write(&req),
                _ => self
                    .conn
                    .reply_status(&req, owrt_ubus::status::METHOD_NOT_FOUND, None),
            },
            Incoming::Invoke(req) => {
                self.conn
                    .reply_status(&req, owrt_ubus::status::NOT_FOUND, None)
            }
            Incoming::SubscribeState { objid, active } if objid == self.objid => {
                self.has_subscribers = active;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// `spinning`: this round was entered from a zero-timeout poll.
    fn drain_syslog(&mut self, spinning: bool) {
        let mut buf = [0u8; LINE_SIZE];
        // A continuously writing producer must not starve streams, ubus or
        // the reconnect deadline. Remaining datagrams keep POLLIN asserted.
        let mut received = 0;
        while received < 256 {
            match self.syslog.recv(&mut buf[..LINE_SIZE - 1]) {
                Ok(0) => break,
                Ok(n) => {
                    self.add(&buf[..n], SOURCE_SYSLOG);
                    received += 1;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        // Two datagrams in one wakeup, or one more while spinning, means the
        // producer is still writing.
        self.spin = if received >= 2 || (spinning && received >= 1) {
            BURST_SPINS
        } else {
            0
        };
        self.flush_batch();
    }

    fn drain_kmsg(&mut self) {
        let Some(kmsg) = self.kmsg.as_mut() else {
            return;
        };
        let mut chunk = [0u8; 4096];
        if let Ok(n) = kmsg.read(&mut chunk) {
            let mut pending = std::mem::take(&mut self.kmsg_buf);
            kernel_lines(&mut pending, &chunk[..n], |line| {
                self.add(line, SOURCE_KLOG)
            });
            self.kmsg_buf = pending;
        }
        self.flush_batch();
    }

    /// Poll set for one loop iteration; returns the first client index.
    fn poll_set(&mut self, with_bus: bool) -> usize {
        self.fds.clear();
        if with_bus {
            self.fds.push(sys::PollFd {
                fd: self.conn.as_raw_fd(),
                events: sys::POLLIN,
                revents: 0,
            });
        }
        self.fds.push(sys::PollFd {
            fd: self.syslog.as_raw_fd(),
            events: sys::POLLIN,
            revents: 0,
        });
        if let Some(kmsg) = &self.kmsg {
            self.fds.push(sys::PollFd {
                fd: kmsg.as_raw_fd(),
                events: sys::POLLIN,
                revents: 0,
            });
        }
        let client_base = self.fds.len();
        self.fds.extend(self.clients.iter().map(Client::poll_fd));
        client_base
    }

    /// libubus ubus_auto_connect(): after the connection to ubusd is lost,
    /// retry every second and register the object again; the ring buffer and
    /// the stream clients survive (C logd behaves the same way).
    fn reconnect(&mut self) {
        // C `ubus_reconnect()` closes the old socket before it connects
        // (libubus-io.c:421-426), so ubusd tears the stale client down and
        // frees the `log` path. Keeping it open means every `add_object("log")`
        // is refused with INVALID_ARGUMENT while ubusd is alive -- logd would
        // retry at 1 Hz forever and nothing would serve `log` again.
        let _ = self.conn.shutdown();
        self.has_subscribers = false;
        let mut retry_at = Instant::now() + Duration::from_secs(1);
        loop {
            // keep collecting syslog/kmsg while ubusd is away (uloop keeps
            // servicing those fds in C logd too)
            let client_base = self.poll_set(false);
            let timeout = retry_at
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(1000) as i32;
            if sys::poll_fds(&mut self.fds, timeout).is_ok() {
                flush_ready_clients(&mut self.clients, &self.fds[client_base..]);
                if self.fds[0].revents & sys::POLLIN != 0 {
                    self.drain_syslog(false);
                }
                if self.kmsg.is_some() && self.fds[1].revents & sys::POLLIN != 0 {
                    self.drain_kmsg();
                }
            }
            // Stream readiness and incoming logs may wake us continuously;
            // they must not turn a one-second retry into a busy connect loop.
            if Instant::now() < retry_at {
                continue;
            }
            if let Ok(mut conn) = Connection::connect(self.ubus_socket.as_deref()) {
                match register_log(&mut conn) {
                    Ok(id) => {
                        self.conn = conn;
                        self.objid = id;
                        self.has_subscribers = false;
                        return;
                    }
                    Err(error) => eprintln!("logd-rs: failed to add object: {error}"),
                }
            }
            retry_at = Instant::now() + Duration::from_secs(1);
        }
    }

    fn run(&mut self) -> io::Result<()> {
        loop {
            if let Err(error) = self.run_connected() {
                eprintln!("logd-rs: ubus connection lost: {error}");
                self.reconnect();
            }
        }
    }

    fn run_connected(&mut self) -> io::Result<()> {
        loop {
            while self.conn.has_pending() {
                let incoming = self.conn.read_incoming()?;
                self.handle_incoming(incoming)?;
            }
            let client_base = self.poll_set(true);
            let kmsg_index = self.kmsg.is_some().then_some(2);
            let spinning = self.spin > 0;
            if spinning {
                self.spin -= 1;
            }
            sys::poll_fds(&mut self.fds, if spinning { 0 } else { -1 })?;
            // add()/read may compact or append clients. Apply this snapshot
            // first, while every result still names the stream we polled.
            flush_ready_clients(&mut self.clients, &self.fds[client_base..]);
            if self.fds[0].revents & (sys::POLLIN | sys::POLLERR | sys::POLLHUP) != 0 {
                let incoming = self.conn.read_incoming()?;
                self.handle_incoming(incoming)?;
            }
            if self.fds[1].revents & sys::POLLIN != 0 {
                self.drain_syslog(spinning);
            }
            if let Some(index) = kmsg_index {
                if self.fds[index].revents & sys::POLLIN != 0 {
                    self.drain_kmsg();
                }
            }
        }
    }
}

fn lookup_user(name: &str) -> Option<(u32, u32)> {
    // getpwnam is byte-based: a non-UTF-8 comment field elsewhere in the file must not hide the user
    let passwd = std::fs::read("/etc/passwd")
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())?;
    passwd.lines().find_map(|line| {
        let mut parts = line.split(':');
        if parts.next()? != name {
            return None;
        }
        parts.next()?;
        let uid = parts.next()?.parse().ok()?;
        let gid = parts.next()?.parse().ok()?;
        Some((uid, gid))
    })
}

fn open_syslog(path: &str) -> io::Result<UnixDatagram> {
    let _ = std::fs::remove_file(path);
    let socket = UnixDatagram::bind(path)?;
    socket.set_nonblocking(true)?;
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o666))?;
    Ok(socket)
}

fn main() {
    let options = match parse_args() {
        Ok(options) => options,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "logd-rs: {error}");
            std::process::exit(64);
        }
    };
    sys::ignore_signal(sys::SIGPIPE);
    let syslog = match open_syslog(&options.log_socket) {
        Ok(socket) => socket,
        Err(error) => {
            let _ = writeln!(
                std::io::stderr(),
                "logd-rs: failed to open {}: {error}",
                options.log_socket
            );
            std::process::exit(1);
        }
    };
    let kmsg = options.kmsg.as_deref().and_then(|path| {
        let file = std::fs::OpenOptions::new().read(true).open(path);
        match file {
            Ok(file) => {
                let _ = sys::set_nonblocking(file.as_raw_fd());
                Some(file)
            }
            Err(error) => {
                let _ = writeln!(std::io::stderr(), "logd-rs: failed to open {path}: {error}");
                None
            }
        }
    });
    let mut conn = match Connection::connect(options.ubus_socket.as_deref()) {
        Ok(conn) => conn,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "logd-rs: ubus connect failed: {error}");
            std::process::exit(1);
        }
    };
    let objid = match register_log(&mut conn) {
        Ok(id) => id,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "logd-rs: failed to add object: {error}");
            std::process::exit(1);
        }
    };
    if let Some(user) = &options.user {
        match lookup_user(user) {
            Some((uid, gid)) => {
                if let Err(error) = sys::drop_privileges(uid, gid) {
                    let _ = writeln!(std::io::stderr(), "logd-rs: setuid/setgid failed: {error}");
                    std::process::exit(1);
                }
            }
            None => {
                let _ = writeln!(
                    std::io::stderr(),
                    "logd-rs: user {user} not found, staying root"
                );
            }
        }
    }
    let mut daemon = Daemon {
        ubus_socket: options.ubus_socket,
        conn,
        objid,
        ring: Ring::new(options.log_size),
        max_stream_pending: stream_pending_limit(options.log_size as usize),
        clients: Vec::new(),
        has_subscribers: false,
        syslog,
        kmsg,
        kmsg_buf: Vec::new(),
        batch: Vec::new(),
        reply: Vec::new(),
        fds: Vec::new(),
        spin: 0,
    };
    if let Err(error) = daemon.run() {
        let _ = writeln!(std::io::stderr(), "logd-rs: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    #[test]
    fn kernel_input_emits_only_complete_lines_at_every_chunk_boundary() {
        let bytes = b"\n<4>a\xff\n\nb\npartial";
        for first in 0..=bytes.len() {
            for second in first..=bytes.len() {
                let mut pending = Vec::new();
                let mut output = Vec::new();
                for chunk in [&bytes[..first], &bytes[first..second], &bytes[second..]] {
                    kernel_lines(&mut pending, chunk, |line| output.push(line.to_vec()));
                }
                assert_eq!(output, [b"".as_slice(), b"<4>a\xff", b"", b"b"]);
                assert_eq!(pending, b"partial");
            }
        }
        let mut pending = Vec::new();
        let line = b"ordinary\n";
        kernel_lines(&mut pending, line, |text| {
            assert_eq!(text, b"ordinary");
            assert_eq!(text.as_ptr(), line.as_ptr());
        });
        assert_eq!(pending.capacity(), 0);
    }

    #[test]
    fn read_policy_keeps_first_matching_type_and_signed_lines() {
        let mut b = owrt_ubus::BlobBuf::new();
        b.msg_u16("lines", 7)
            .msg_u32("stream", 1)
            .msg_u32("oneshot", 1);
        assert_eq!(
            ReadOptions::parse(b.payload()),
            ReadOptions {
                lines: None,
                stream: true,
                oneshot: false
            }
        );
        b.msg_u32("lines", u32::MAX)
            .msg_bool("stream", false)
            .msg_bool("oneshot", true)
            .msg_u32("lines", 0)
            .msg_bool("stream", true)
            .msg_bool("oneshot", false);
        assert_eq!(
            ReadOptions::parse(b.payload()),
            ReadOptions {
                lines: Some(-1),
                stream: false,
                oneshot: true
            }
        );
        b.reset();
        b.msg_u32("lines", 0).msg_u32("lines", 1);
        assert_eq!(ReadOptions::parse(b.payload()).lines, Some(0));
    }

    #[test]
    fn write_policy_skips_other_types_and_truncates_first_string_as_bytes() {
        let mut b = owrt_ubus::BlobBuf::new();
        b.msg_u32("event", 7);
        assert_eq!(write_event(b.payload()), None);
        let text = format!("{}é", "x".repeat(LINE_SIZE - 2));
        b.msg_string("event", &text).msg_string("event", "second");
        let raw = write_event(b.payload()).unwrap();
        assert_eq!(raw, &text.as_bytes()[..LINE_SIZE - 1]);
        assert_eq!(raw.last(), Some(&0xc3));
    }

    #[test]
    fn read_distinguishes_absent_and_zero_lines_and_preflights_the_wire_limit() {
        let limit = owrt_ubus::msg::MAX_MSGLEN - 16;
        let size = limit - REPLY_HEADER_LEN - table_len(0);
        let mut ring = Ring::new((limit + 1024).try_into().unwrap());
        ring.add(&vec![b'x'; size - 1], 0, 1, 0);
        let mut out = Vec::new();
        encode_reply(&mut out, history(&ring, Some(0))).unwrap();
        assert_eq!(out.len(), REPLY_HEADER_LEN);
        encode_reply(&mut out, history(&ring, None)).unwrap();
        assert_eq!(out.len(), limit);
        ring.add(b"y", 0, 1, 0);
        assert_eq!(history(&ring, Some(1)).next().unwrap().msg(), b"y");
        assert_eq!(history(&ring, Some(-1)).count(), 0);
        let mut tiny = Vec::new();
        assert_eq!(
            encode_reply(&mut tiny, history(&ring, None)),
            Err(limit + table_len(2))
        );
        assert_eq!(tiny.capacity(), 0);
    }

    #[test]
    fn log_size_preserves_default_and_rejects_unrepresentable_offsets() {
        for value in ["0", "-1", "-9223372036854775808"] {
            assert_eq!(parse_log_size(value).unwrap(), 16 * 1024);
        }
        assert_eq!(parse_log_size("2048").unwrap(), 2 * 1024 * 1024);
        assert_eq!(parse_log_size("4194303").unwrap(), u32::MAX - 1023);
        for value in [
            "4194304",
            "18014398509481984",
            "9223372036854775807",
            "invalid",
        ] {
            assert!(parse_log_size(value).is_err(), "invalid ring size: {value}");
        }
    }

    #[test]
    fn stream_budget_holds_the_most_expensive_full_ring() {
        assert_eq!(stream_pending_limit(128 * 1024), MAX_STREAM_PENDING);
        let capacity = 2048 * 1024;
        let mut ring = Ring::new(capacity.try_into().unwrap());
        // Minimal messages maximize frame overhead relative to arena storage.
        for _ in 0..capacity / (ring::HEAD + 4) + 1 {
            ring.add(b"", 0, 1, 0);
        }
        let backlog: usize = ring.list(0).map(|record| frame_len(record.size())).sum();
        assert!(backlog > MAX_TOTAL_PENDING);
        assert!(backlog <= stream_pending_limit(capacity));
    }

    fn nonblocking(fd: impl AsFd) {
        let flags = rustix::fs::fcntl_getfl(&fd).unwrap();
        rustix::fs::fcntl_setfl(fd, flags | rustix::fs::OFlags::NONBLOCK).unwrap();
    }

    /// A stream client over a pipe, as the daemon creates them.
    fn pair(pending: Vec<u8>, oneshot: bool) -> (File, Client) {
        let (read_end, write_end) = io::pipe().unwrap();
        let write_end = OwnedFd::from(write_end);
        nonblocking(&write_end);
        (
            File::from(OwnedFd::from(read_end)),
            Client {
                fd: write_end,
                pending,
                sent: 0,
                oneshot,
            },
        )
    }

    fn fill_pipe(client: &Client) {
        loop {
            match write_fd(&client.fd, &[b'x'; 65536]) {
                Ok(n) => assert!(n > 0),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => panic!("fill pipe: {e}"),
            }
        }
    }

    fn read_available(reader: &mut File) -> Vec<u8> {
        nonblocking(&*reader);
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 65536];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => bytes.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => panic!("{e}"),
            }
        }
        bytes
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn stream_pipes_get_the_larger_capacity() {
        let (_reader, client) = pair(Vec::new(), false);
        set_pipe_capacity(&client.fd, PIPE_CAPACITY).unwrap();
        let size = rustix::pipe::fcntl_getpipe_size(&client.fd).unwrap();
        assert_eq!(size, PIPE_CAPACITY as usize);
        // and such a pipe takes a whole 200 KiB burst in one write
        let big = vec![7u8; 200_000];
        assert_eq!(client.write_direct(&big).unwrap(), big.len());
    }

    #[test]
    fn one_streams_hangup_does_not_close_the_next_stream() {
        let (closed, first) = pair(vec![1], false);
        let (mut healthy, second) = pair(b"still connected".to_vec(), false);
        let mut clients = vec![first, second];
        let mut fds: Vec<_> = clients.iter().map(Client::poll_fd).collect();
        drop(closed);
        sys::poll_fds(&mut fds, 1000).unwrap();
        assert_ne!(fds[0].revents & (sys::POLLERR | sys::POLLHUP), 0);
        assert_ne!(fds[1].revents & sys::POLLOUT, 0);
        flush_ready_clients(&mut clients, &fds);
        assert_eq!(clients.len(), 1);
        let mut bytes = [0; 15];
        healthy.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"still connected");
        assert!(read_available(&mut healthy).is_empty());
    }

    #[test]
    fn write_readiness_finishes_oneshot_without_another_log_record() {
        let (mut reader, client) = pair(b"queued history".to_vec(), true);
        let mut clients = vec![client];
        let mut fds: Vec<_> = clients.iter().map(Client::poll_fd).collect();
        sys::poll_fds(&mut fds, 1000).unwrap();
        flush_ready_clients(&mut clients, &fds);
        assert!(clients.is_empty());
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"queued history");
    }

    #[test]
    fn full_aggregate_backlog_drops_a_lagging_stream_not_the_healthy_first_reader() {
        let (mut healthy, first) = pair(Vec::new(), false);
        let mut clients = vec![first];
        let mut slow_readers = Vec::new();
        for _ in 0..8 {
            let (reader, client) = pair(vec![b'x'; MAX_TOTAL_PENDING / 8], false);
            // Fill the kernel pipe too: a late flush must not make this
            // supposedly stalled consumer healthy by itself.
            fill_pipe(&client);
            slow_readers.push(reader);
            clients.push(client);
        }
        send_to_clients(&mut clients, b"live record", MAX_STREAM_PENDING);
        assert_eq!(clients.len(), 8);
        assert!(clients.iter().map(Client::queued).sum::<usize>() <= MAX_TOTAL_PENDING);
        let mut bytes = [0; 11];
        healthy.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"live record");
        assert!(read_available(&mut healthy).is_empty());
    }

    #[test]
    fn a_batch_reaches_every_stream_once_and_in_order() {
        // Frames of one input round go out as one write per stream; a
        // stream that was already lagging gets them appended after its
        // queue, and nothing is duplicated or reordered.
        let (mut fast, first) = pair(Vec::new(), false);
        let (mut lagging, second) = pair(b"old-backlog|".to_vec(), false);
        let mut clients = vec![first, second];
        let batch: Vec<u8> = (0..300)
            .flat_map(|i| format!("frame-{i:03}|").into_bytes())
            .collect();
        send_to_clients(&mut clients, &batch, MAX_STREAM_PENDING);
        assert_eq!(clients.len(), 2);
        assert_eq!(read_available(&mut fast), batch);
        let mut expected = b"old-backlog|".to_vec();
        expected.extend_from_slice(&batch);
        assert_eq!(read_available(&mut lagging), expected);
        assert!(clients.iter().all(|c| c.queued() == 0));
        // a second round follows without repeating the first
        send_to_clients(&mut clients, b"next|", MAX_STREAM_PENDING);
        assert_eq!(read_available(&mut fast), b"next|");
        assert_eq!(read_available(&mut lagging), b"next|");
    }

    #[test]
    fn a_full_pipe_queues_the_remainder_and_drains_it_later_in_order() {
        let (mut reader, client) = pair(Vec::new(), false);
        fill_pipe(&client);
        let kernel_held = read_available(&mut reader);
        assert!(!kernel_held.is_empty());
        let mut clients = vec![client];
        // pipe is empty now; a batch larger than the pipe is split between
        // the kernel and the client queue
        // Make the unsent suffix itself exceed RETAINED_QUEUE, independent
        // of the host's default pipe capacity.
        let len = kernel_held.len() + RETAINED_QUEUE + 1;
        let big: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        send_to_clients(&mut clients, &big, MAX_STREAM_PENDING);
        assert_eq!(clients.len(), 1);
        let queued = clients[0].queued();
        assert!(
            queued > RETAINED_QUEUE && queued < big.len(),
            "queued {queued}"
        );
        let mut got = read_available(&mut reader);
        assert_eq!(got.len(), big.len() - queued);
        // a later frame joins the queue behind the remainder, not before it
        send_to_clients(&mut clients, b"tail", MAX_STREAM_PENDING);
        while clients[0].queued() > 0 {
            let before = clients[0].queued();
            got.extend(read_available(&mut reader));
            let mut fds: Vec<_> = clients.iter().map(Client::poll_fd).collect();
            sys::poll_fds(&mut fds, 1000).unwrap();
            flush_ready_clients(&mut clients, &fds);
            assert_eq!(clients.len(), 1);
            assert!(
                clients[0].queued() < before,
                "ready writer made no progress"
            );
        }
        got.extend(read_available(&mut reader));
        let mut expected = big;
        expected.extend_from_slice(b"tail");
        assert_eq!(got, expected);
        assert!(
            clients[0].pending.capacity() <= RETAINED_QUEUE,
            "drained queue keeps bounded storage"
        );
    }

    #[test]
    fn oneshot_client_closes_after_its_backlog_even_when_delivered_by_a_batch() {
        let (mut reader, client) = pair(Vec::new(), true);
        let mut clients = vec![client];
        send_to_clients(&mut clients, b"only this", MAX_STREAM_PENDING);
        assert!(clients.is_empty(), "delivered oneshot must close");
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"only this");
    }

    #[test]
    fn oneshot_stream_closes_after_immediate_history_write() {
        let (mut reader, mut client) = pair(b"history".to_vec(), true);
        assert!(!client.flush());
        drop(client);
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"history");
    }

    #[test]
    fn queued_oneshot_stream_includes_live_records_before_closing() {
        let (mut reader, mut client) = pair(b"history|".to_vec(), true);
        fill_pipe(&client);
        assert!(client.flush());
        assert_eq!(client.queued(), b"history|".len());
        let mut clients = vec![client];
        send_to_clients(&mut clients, b"live-1|live-2|", MAX_STREAM_PENDING);
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].queued(), b"history|live-1|live-2|".len());

        let filler = read_available(&mut reader);
        assert!(!filler.is_empty());
        assert!(filler.iter().all(|&byte| byte == b'x'));
        let mut fds = [clients[0].poll_fd()];
        sys::poll_fds(&mut fds, 1000).unwrap();
        flush_ready_clients(&mut clients, &fds);
        assert!(clients.is_empty());

        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"history|live-1|live-2|");
    }
}
