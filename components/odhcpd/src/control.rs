//! A single bounded ubus worker. The protocol owner never waits for bus I/O.

use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use owrt_ubus::json::Json;
use owrt_ubus::readiness::Poller;
use owrt_ubus::{blob, status, Connection, Incoming, MsgType, Request};

use crate::config::NetworkInterface;

const IO_MS: i32 = 100;
// A full netifd dump may wait behind interface work during boot. Keep its
// deadline separate from short replies/notifications; only this worker waits.
const DUMP_MS: i32 = 2000;
const RETRY: Duration = Duration::from_secs(1);
const CAPACITY: usize = 8;
const MAX_REQUEST_BYTES: usize = 16 * 1024;
const WAKE: u64 = 1;
const CONNECTION: u64 = 2;

pub const METHODS: &[(&str, &[(&str, MsgType)])] = &[
    ("ipv6leases", &[]),
    ("ipv6ra", &[]),
    (
        "add_lease",
        &[
            ("ip", MsgType::String),
            ("mac", MsgType::Array),
            ("duid", MsgType::Array),
            ("hostid", MsgType::String),
            ("leasetime", MsgType::String),
            ("name", MsgType::String),
        ],
    ),
];

#[derive(Debug)]
struct CallPermit(Arc<AtomicUsize>);

impl Drop for CallPermit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

fn acquire_permit(in_flight: &Arc<AtomicUsize>) -> Option<CallPermit> {
    // Only the worker acquires permits; the owner and reply queue may release
    // them concurrently. Keep each accepted call counted until its reply dies.
    if in_flight.load(Ordering::Acquire) >= CAPACITY {
        return None;
    }
    in_flight.fetch_add(1, Ordering::AcqRel);
    Some(CallPermit(in_flight.clone()))
}

#[derive(Debug)]
pub struct Call {
    /// Requests belong to one connection; never reply using a newer session.
    pub generation: u64,
    pub request: Request,
    _permit: Option<CallPermit>,
}

#[derive(Debug)]
pub enum Event {
    Request(Call),
    Network {
        generation: u64,
        interfaces: Vec<NetworkInterface>,
    },
    Connected {
        generation: u64,
    },
    Disconnected {
        generation: u64,
    },
}

struct Reply {
    call: Call,
    fields: Vec<u8>,
    code: i32,
}

#[derive(Clone)]
struct WorkerShared {
    stop: Arc<AtomicBool>,
    waiting_for_event_space: Arc<AtomicBool>,
    refresh_requested: Arc<AtomicBool>,
    in_flight_calls: Arc<AtomicUsize>,
    ignored_interfaces: Arc<RwLock<Vec<String>>>,
    #[cfg(test)]
    poll_returns: Arc<AtomicUsize>,
}

pub struct Bus {
    commands: SyncSender<Reply>,
    events: Receiver<Event>,
    wake: UnixStream,
    stop: Arc<AtomicBool>,
    waiting_for_event_space: Arc<AtomicBool>,
    refresh_requested: Arc<AtomicBool>,
    ignored_interfaces: Arc<RwLock<Vec<String>>>,
    worker: Option<JoinHandle<()>>,
    #[cfg(test)]
    in_flight_calls: Arc<AtomicUsize>,
    #[cfg(test)]
    before_wake_read: Option<Box<dyn FnOnce() + Send>>,
    #[cfg(test)]
    poll_returns: Arc<AtomicUsize>,
}

impl Bus {
    pub fn start(socket: Option<String>) -> io::Result<Self> {
        let (wake, worker_wake) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        worker_wake.set_nonblocking(true)?;
        let (commands, command_rx) = mpsc::sync_channel(CAPACITY);
        let (event_tx, events) = mpsc::sync_channel(CAPACITY);
        let stop = Arc::new(AtomicBool::new(false));
        let waiting_for_event_space = Arc::new(AtomicBool::new(false));
        let refresh_requested = Arc::new(AtomicBool::new(false));
        let in_flight_calls = Arc::new(AtomicUsize::new(0));
        #[cfg(test)]
        let poll_returns = Arc::new(AtomicUsize::new(0));
        let ignored_interfaces = Arc::new(RwLock::new(Vec::new()));
        let shared = WorkerShared {
            stop: stop.clone(),
            waiting_for_event_space: waiting_for_event_space.clone(),
            refresh_requested: refresh_requested.clone(),
            in_flight_calls: in_flight_calls.clone(),
            ignored_interfaces: ignored_interfaces.clone(),
            #[cfg(test)]
            poll_returns: poll_returns.clone(),
        };
        let worker = thread::Builder::new()
            .name("odhcpd-ubus".into())
            .stack_size(128 * 1024)
            .spawn(move || run(socket, worker_wake, command_rx, event_tx, shared))?;
        Ok(Self {
            commands,
            events,
            wake,
            stop,
            waiting_for_event_space,
            refresh_requested,
            ignored_interfaces,
            worker: Some(worker),
            #[cfg(test)]
            in_flight_calls,
            #[cfg(test)]
            before_wake_read: None,
            #[cfg(test)]
            poll_returns,
        })
    }

    pub fn as_raw_fd(&self) -> RawFd {
        self.wake.as_raw_fd()
    }

    /// Drain until None after every wakeup, including wakeups without events.
    pub fn try_event(&mut self) -> io::Result<Option<Event>> {
        #[cfg(test)]
        if let Some(hook) = self.before_wake_read.take() {
            hook();
        }
        // Consume at most one notification before checking the queue. A
        // publication after this read either enters the queue before try_recv,
        // or retains its notification for the owner's next readiness wait.
        // Reading after try_recv(Empty) could swallow that sole notification.
        // One byte also preserves readiness when the owner reaches its drain
        // budget with additional events still queued.
        let mut byte = [0u8; 1];
        loop {
            match self.wake.read(&mut byte) {
                Ok(_) => break,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(match self.events.try_recv() {
            Ok(event) => {
                // A full output queue needs a capacity notification, not a
                // periodic worker poll. Publish the flag before its try_send
                // so a concurrent dequeue cannot miss the wake requirement.
                if self.waiting_for_event_space.load(Ordering::SeqCst) {
                    notify(&self.wake);
                }
                Some(event)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "ubus worker stopped",
                ))
            }
        })
    }

    pub fn reply(&self, call: Call, fields: Vec<u8>, code: i32) -> io::Result<()> {
        self.commands
            .try_send(Reply { call, fields, code })
            .map_err(|error| match error {
                TrySendError::Full(_) => {
                    io::Error::new(io::ErrorKind::WouldBlock, "ubus reply queue full")
                }
                TrySendError::Disconnected(_) => {
                    io::Error::new(io::ErrorKind::BrokenPipe, "ubus worker stopped")
                }
            })?;
        notify(&self.wake);
        Ok(())
    }

    pub fn refresh(&self) -> io::Result<()> {
        self.refresh_requested.store(true, Ordering::Release);
        notify(&self.wake);
        Ok(())
    }

    /// Replace the notification policy even when the bounded command queue is
    /// full. The worker holds a read lock only while comparing one interface
    /// name; neither side performs I/O while holding this lock.
    pub fn set_ignored_interfaces(&self, names: Vec<String>) {
        let mut ignored = self
            .ignored_interfaces
            .write()
            .expect("ignored interface policy lock poisoned");
        *ignored = names;
    }

    /// Worker operations check this stop flag between steps. A pending dump
    /// has a two-second bound; other operations use 100 ms. This joins only the
    /// owned worker, never another service or the protocol event loop.
    pub fn stop(&mut self) -> io::Result<()> {
        self.stop.store(true, Ordering::Release);
        notify(&self.wake);
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| io::Error::other("ubus worker panicked"))?;
        }
        Ok(())
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn notify(mut wake: &UnixStream) {
    // The channel is the state; a full wake socket already makes poll readable.
    loop {
        match wake.write(&[1]) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            _ => break,
        }
    }
}

fn drain_wake(mut wake: &UnixStream) {
    let mut bytes = [0u8; 64];
    loop {
        match wake.read(&mut bytes) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

fn emit(events: &SyncSender<Event>, wake: &UnixStream, event: Event) -> Option<Event> {
    match events.try_send(event) {
        Ok(()) => {
            notify(wake);
            None
        }
        Err(TrySendError::Full(event)) => Some(event),
        Err(TrySendError::Disconnected(_)) => None,
    }
}

fn emit_latest_network(
    events: &SyncSender<Event>,
    wake: &UnixStream,
    waiting_for_event_space: &AtomicBool,
    event: Event,
) -> Option<Event> {
    // If a dequeue happens before the failed send, capacity becomes available
    // and this send succeeds. If it happens after, the owner observes this flag
    // and wakes us. Neither ordering requires a timer to discover free space.
    waiting_for_event_space.store(true, Ordering::SeqCst);
    let pending = emit(events, wake, event);
    if pending.is_none() {
        waiting_for_event_space.store(false, Ordering::SeqCst);
    }
    pending
}

fn poll_timeout(connected: bool, incoming_pending: bool, retry_at: Instant, now: Instant) -> i32 {
    if incoming_pending {
        0
    } else if !connected {
        // Round up so sub-millisecond remainder cannot cause a retry spin.
        let left = retry_at.saturating_duration_since(now);
        (left.as_millis() + u128::from(!left.subsec_nanos().is_multiple_of(1_000_000)))
            .min(i32::MAX as u128) as i32
    } else {
        -1
    }
}

fn check_stop(stop: &AtomicBool) -> io::Result<()> {
    if stop.load(Ordering::Acquire) {
        Err(io::Error::from(io::ErrorKind::Interrupted))
    } else {
        Ok(())
    }
}

fn notification_ignored(fields: &[u8], ignored_interfaces: &RwLock<Vec<String>>) -> bool {
    let Some(name) = blob::fields(fields)
        .filter(|field| field.name == "interface")
        .find_map(|field| field.as_str())
    else {
        return false;
    };
    ignored_interfaces
        .read()
        .expect("ignored interface policy lock poisoned")
        .iter()
        .any(|ignored| ignored == name)
}

struct Session {
    connection: Connection,
    dhcp: u32,
    subscriber: u32,
    events: u32,
    netifd: Option<u32>,
    dump_needed: bool,
}

impl Session {
    fn connect(socket: Option<&str>, stop: &AtomicBool) -> io::Result<Self> {
        check_stop(stop)?;
        let mut connection =
            Connection::connect_timeout(socket, Duration::from_millis(IO_MS as u64))?;
        connection.set_server_io_timeout(Duration::from_millis(IO_MS as u64));
        check_stop(stop)?;
        let dhcp = connection.add_object("dhcp", METHODS, IO_MS)?;
        check_stop(stop)?;
        let subscriber = connection.add_anonymous_object(IO_MS)?;
        check_stop(stop)?;
        let events = connection.add_anonymous_object(IO_MS)?;
        check_stop(stop)?;
        connection.register_event_handler(events, Some("ubus.object.*"), IO_MS)?;
        check_stop(stop)?;
        let netifd = match connection.lookup_id("network.interface", IO_MS) {
            Ok(id) => Some(id),
            Err(error) if owrt_ubus::conn::error_status(&error) == Some(status::NOT_FOUND) => None,
            Err(error) => return Err(error),
        };
        if let Some(id) = netifd {
            check_stop(stop)?;
            connection.subscribe(subscriber, id, IO_MS)?;
        }
        Ok(Self {
            connection,
            dhcp,
            subscriber,
            events,
            netifd,
            dump_needed: netifd.is_some(),
        })
    }

    fn dump(&mut self) -> io::Result<Option<Vec<NetworkInterface>>> {
        self.dump_needed = false;
        let Some(id) = self.netifd else {
            return Ok(None);
        };
        let reply = self.connection.invoke(id, "dump", &[], DUMP_MS)?;
        let data = owrt_ubus::convert::fields_to_json(&reply.fields_view())
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        parse_network_dump(&data).map(Some)
    }

    fn incoming(
        &mut self,
        incoming: Incoming,
        generation: u64,
        stop: &AtomicBool,
        ignored_interfaces: &RwLock<Vec<String>>,
    ) -> io::Result<Option<Call>> {
        let Incoming::Invoke(request) = incoming else {
            return Ok(None);
        };
        if request.objid == self.dhcp {
            if !METHODS.iter().any(|(method, _)| *method == request.method) {
                self.connection
                    .reply_status(&request, status::METHOD_NOT_FOUND, None)?;
                self.connection.recycle_request(request);
                return Ok(None);
            }
            if request.data.len() > MAX_REQUEST_BYTES {
                self.connection
                    .reply_status(&request, status::NO_MEMORY, None)?;
                self.connection.recycle_request(request);
                return Ok(None);
            }
            return Ok(Some(Call {
                generation,
                request,
                _permit: None,
            }));
        }
        if request.objid == self.subscriber {
            if !notification_ignored(&request.data, ignored_interfaces) {
                self.dump_needed = true;
            }
        } else if request.objid == self.events {
            let data = match owrt_ubus::convert::fields_to_json(&request.data) {
                Ok(data) => data,
                Err(_) => {
                    self.connection
                        .reply_status(&request, status::INVALID_ARGUMENT, None)?;
                    self.connection.recycle_request(request);
                    return Ok(None);
                }
            };
            if data.get("path").and_then(Json::as_str) == Some("network.interface") {
                if request.method == "ubus.object.add" {
                    let id = blob::fields(&request.data)
                        .find(|field| field.name == "id")
                        .and_then(|field| field.as_u32());
                    if let Some(id) = id {
                        self.connection.subscribe(self.subscriber, id, IO_MS)?;
                        check_stop(stop)?;
                        self.netifd = Some(id);
                        self.dump_needed = true;
                    }
                } else if request.method == "ubus.object.remove" {
                    self.netifd = None;
                    self.dump_needed = false;
                }
            }
        }
        self.connection.reply_status(&request, status::OK, None)?;
        self.connection.recycle_request(request);
        Ok(None)
    }
}

pub fn parse_network_dump(data: &Json) -> io::Result<Vec<NetworkInterface>> {
    let interfaces = data
        .get("interface")
        .and_then(Json::as_array)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "netifd dump has no interface array",
            )
        })?;
    let mut result = Vec::with_capacity(interfaces.len());
    for interface in interfaces {
        let Some(name) = interface.get("interface").and_then(Json::as_str) else {
            continue;
        };
        let Some(data @ Json::Object(_)) = interface.get("data") else {
            continue;
        };
        result.push(NetworkInterface {
            name: name.into(),
            device: interface
                .get("l3_device")
                .and_then(Json::as_str)
                .map(str::to_owned),
            up: matches!(interface.get("up"), Some(Json::Bool(true))),
            data: data.clone(),
        });
    }
    Ok(result)
}

fn run(
    socket: Option<String>,
    wake: UnixStream,
    commands: Receiver<Reply>,
    events: SyncSender<Event>,
    shared: WorkerShared,
) {
    let Ok(mut poller) = Poller::new() else {
        return;
    };
    if poller.add(wake.as_raw_fd(), WAKE, false).is_err() {
        return;
    }
    let mut session: Option<Session> = None;
    let mut generation = 0u64;
    let mut retry_at = Instant::now();
    let mut ready = Vec::new();
    let mut pending_network: Option<Event> = None;
    while !shared.stop.load(Ordering::Acquire) {
        if session.is_none() && Instant::now() >= retry_at {
            retry_at = Instant::now() + RETRY;
            if let Ok(opened) = Session::connect(socket.as_deref(), &shared.stop) {
                if poller
                    .add(opened.connection.as_raw_fd(), CONNECTION, false)
                    .is_err()
                {
                    return;
                }
                generation = generation.wrapping_add(1);
                session = Some(opened);
                let _ = emit(&events, &wake, Event::Connected { generation });
            }
        }
        let mut failed = false;
        loop {
            match commands.try_recv() {
                Ok(Reply { call, fields, code }) => {
                    let Call {
                        generation: call_generation,
                        request,
                        _permit,
                    } = call;
                    if let Some(session) =
                        session.as_mut().filter(|_| call_generation == generation)
                    {
                        let result = if fields.is_empty() {
                            session.connection.reply_status(&request, code, None)
                        } else {
                            session
                                .connection
                                .reply_data_status(&request, &fields, code)
                        };
                        if result.is_err() {
                            failed = true;
                        }
                        session.connection.recycle_request(request);
                    }
                    drop(_permit);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
            if shared.stop.load(Ordering::Acquire) {
                return;
            }
        }
        if !failed {
            if let Some(session) = session.as_mut() {
                // Drain queued notifications before issuing a replacement dump.
                for _ in 0..32 {
                    let incoming = match session.connection.incoming_if_complete() {
                        Ok(Some(incoming)) => incoming,
                        Ok(None) => break,
                        Err(_) => {
                            failed = true;
                            break;
                        }
                    };
                    match session.incoming(
                        incoming,
                        generation,
                        &shared.stop,
                        &shared.ignored_interfaces,
                    ) {
                        Ok(Some(mut call)) => {
                            let rejected = match acquire_permit(&shared.in_flight_calls) {
                                Some(permit) => {
                                    call._permit = Some(permit);
                                    match emit(&events, &wake, Event::Request(call)) {
                                        Some(Event::Request(call)) => Some(call),
                                        _ => None,
                                    }
                                }
                                None => Some(call),
                            };
                            if let Some(call) = rejected {
                                if session
                                    .connection
                                    .reply_status(&call.request, status::NO_MEMORY, None)
                                    .is_err()
                                {
                                    failed = true;
                                }
                                session.connection.recycle_request(call.request);
                            }
                        }
                        Ok(None) => {}
                        Err(_) => {
                            failed = true;
                            break;
                        }
                    }
                    if shared.stop.load(Ordering::Acquire) {
                        return;
                    }
                }
                if shared.refresh_requested.swap(false, Ordering::AcqRel) {
                    session.dump_needed = true;
                }
                if !failed && session.dump_needed && !shared.stop.load(Ordering::Acquire) {
                    match session.dump() {
                        Ok(Some(interfaces)) => {
                            pending_network = Some(Event::Network {
                                generation,
                                interfaces,
                            })
                        }
                        Ok(None) => {}
                        Err(_) => failed = true,
                    }
                }
            }
        }
        if failed {
            if let Some(session) = session.take() {
                let _ = poller.remove(session.connection.as_raw_fd());
                // Connection/type IDs and undelivered old snapshots die here.
                pending_network = None;
                shared
                    .waiting_for_event_space
                    .store(false, Ordering::SeqCst);
                let _ = emit(&events, &wake, Event::Disconnected { generation });
            }
            retry_at = Instant::now() + RETRY;
        }
        if let Some(event) = pending_network.take() {
            pending_network =
                emit_latest_network(&events, &wake, &shared.waiting_for_event_space, event);
        }
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
        let timeout = poll_timeout(
            session.is_some(),
            session.as_ref().is_some_and(|s| s.connection.has_pending()),
            retry_at,
            Instant::now(),
        );
        if poller.wait(timeout, &mut ready).is_err() {
            return;
        }
        #[cfg(test)]
        shared.poll_returns.fetch_add(1, Ordering::SeqCst);
        if ready.iter().any(|event| event.token == WAKE) {
            drain_wake(&wake);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_request(method: &str) -> Request {
        Request {
            peer: 0,
            seq: 0,
            objid: 1,
            method: method.into(),
            user: None,
            group: None,
            data: Vec::new(),
            fd: None,
            no_reply: false,
        }
    }

    fn test_bus_with_commands() -> (Bus, Receiver<Reply>, SyncSender<Event>, UnixStream) {
        let (wake, worker_wake) = UnixStream::pair().unwrap();
        wake.set_nonblocking(true).unwrap();
        worker_wake.set_nonblocking(true).unwrap();
        let (commands, command_rx) = mpsc::sync_channel(CAPACITY);
        let (event_tx, events) = mpsc::sync_channel(CAPACITY);
        (
            Bus {
                commands,
                events,
                wake,
                stop: Arc::new(AtomicBool::new(false)),
                waiting_for_event_space: Arc::new(AtomicBool::new(false)),
                refresh_requested: Arc::new(AtomicBool::new(false)),
                in_flight_calls: Arc::new(AtomicUsize::new(0)),
                ignored_interfaces: Arc::new(RwLock::new(Vec::new())),
                worker: None,
                before_wake_read: None,
                poll_returns: Arc::new(AtomicUsize::new(0)),
            },
            command_rx,
            event_tx,
            worker_wake,
        )
    }

    fn test_bus() -> (Bus, SyncSender<Event>, UnixStream) {
        let (bus, _command_rx, event_tx, worker_wake) = test_bus_with_commands();
        (bus, event_tx, worker_wake)
    }

    #[test]
    fn concurrent_publication_during_empty_drain_is_delivered_without_another_event() {
        let (mut bus, events, wake) = test_bus();
        let mut poller = Poller::new().unwrap();
        poller.add(bus.as_raw_fd(), WAKE, false).unwrap();
        // A late notification from an already consumed event can wake the
        // production owner while its queue is empty.
        notify(&wake);
        let (publish, publish_rx) = mpsc::sync_channel(0);
        let (published, published_rx) = mpsc::sync_channel(0);
        let (finish, finish_rx) = mpsc::sync_channel(0);
        let worker = thread::spawn(move || {
            publish_rx.recv().unwrap();
            assert!(emit(&events, &wake, Event::Connected { generation: 17 }).is_none());
            published.send(()).unwrap();
            finish_rx.recv().unwrap();
        });
        // Force publication immediately before the notification read. With
        // the old dequeue-then-read order this was after try_recv(Empty): both
        // notification bytes disappeared and the owner returned None forever.
        bus.before_wake_read = Some(Box::new(move || {
            publish.send(()).unwrap();
            published_rx.recv().unwrap();
        }));
        let mut ready = Vec::new();
        poller.wait(1000, &mut ready).unwrap();
        assert!(ready.iter().any(|event| event.token == WAKE));
        assert!(matches!(
            bus.try_event().unwrap(),
            Some(Event::Connected { generation: 17 })
        ));
        assert!(bus.try_event().unwrap().is_none());
        poller.wait(0, &mut ready).unwrap();
        assert!(ready.is_empty());
        finish.send(()).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn partial_owner_drain_leaves_remaining_events_readable() {
        let (mut bus, events, wake) = test_bus();
        for generation in 0..CAPACITY as u64 {
            assert!(emit(&events, &wake, Event::Connected { generation }).is_none());
        }
        let mut poller = Poller::new().unwrap();
        poller.add(bus.as_raw_fd(), WAKE, false).unwrap();
        let mut ready = Vec::new();
        for generation in 0..CAPACITY as u64 {
            poller.wait(1000, &mut ready).unwrap();
            assert!(ready.iter().any(|event| event.token == WAKE));
            assert!(
                matches!(bus.try_event().unwrap(), Some(Event::Connected { generation: got }) if got == generation)
            );
        }
        assert!(bus.try_event().unwrap().is_none());
        poller.wait(0, &mut ready).unwrap();
        assert!(ready.is_empty());
    }

    #[test]
    fn full_event_queue_wakes_worker_when_owner_frees_capacity() {
        let (mut bus, events, wake) = test_bus();
        for generation in 0..CAPACITY as u64 {
            assert!(emit(&events, &wake, Event::Connected { generation }).is_none());
        }
        let latest = Event::Network {
            generation: 19,
            interfaces: Vec::new(),
        };
        let pending = emit_latest_network(&events, &wake, &bus.waiting_for_event_space, latest);
        assert!(pending.is_some());
        assert!(bus.waiting_for_event_space.load(Ordering::SeqCst));
        let mut poller = Poller::new().unwrap();
        poller.add(wake.as_raw_fd(), WAKE, false).unwrap();
        let mut ready = Vec::new();
        poller.wait(0, &mut ready).unwrap();
        assert!(ready.is_empty());

        // The owner removes exactly one event, without issuing any command.
        // Its capacity notification must release an indefinitely waiting worker.
        assert!(bus.try_event().unwrap().is_some());
        poller.wait(1000, &mut ready).unwrap();
        assert!(ready.iter().any(|event| event.token == WAKE));
        drain_wake(&wake);
        assert!(emit_latest_network(
            &events,
            &wake,
            &bus.waiting_for_event_space,
            pending.unwrap()
        )
        .is_none());
        assert!(!bus.waiting_for_event_space.load(Ordering::SeqCst));
        let mut saw_latest = false;
        while let Some(event) = bus.try_event().unwrap() {
            saw_latest |= matches!(event, Event::Network { generation: 19, .. });
        }
        assert!(saw_latest);
    }

    #[test]
    fn dequeue_before_capacity_wait_registration_does_not_need_a_wake() {
        let (mut bus, events, wake) = test_bus();
        for generation in 0..CAPACITY as u64 {
            assert!(emit(&events, &wake, Event::Connected { generation }).is_none());
        }
        assert!(bus.try_event().unwrap().is_some());
        assert!(emit_latest_network(
            &events,
            &wake,
            &bus.waiting_for_event_space,
            Event::Network {
                generation: 19,
                interfaces: Vec::new()
            }
        )
        .is_none());
        assert!(!bus.waiting_for_event_space.load(Ordering::SeqCst));
    }

    #[test]
    fn only_disconnection_has_a_periodic_retry_deadline() {
        let now = Instant::now();
        assert_eq!(poll_timeout(true, false, now + RETRY, now), -1);
        assert_eq!(poll_timeout(true, true, now + RETRY, now), 0);
        assert_eq!(poll_timeout(false, false, now + RETRY, now), 1000);
        assert_eq!(
            poll_timeout(false, false, now + Duration::from_nanos(1), now),
            1
        );
        assert_eq!(poll_timeout(false, false, now, now), 0);
    }

    #[test]
    fn ignored_notification_policy_updates_even_when_commands_are_full() {
        let (mut bus, _events, _wake) = test_bus();
        let (commands, _command_rx) = mpsc::sync_channel(1);
        assert!(commands
            .try_send(Reply {
                call: Call {
                    generation: 1,
                    request: dummy_request("ipv6leases"),
                    _permit: None,
                },
                fields: Vec::new(),
                code: status::OK,
            })
            .is_ok());
        bus.commands = commands;
        assert!(bus.refresh().is_ok());
        assert!(bus.refresh_requested.load(Ordering::Acquire));
        let mut fields = owrt_ubus::BlobBuf::new();
        fields.msg_string("interface", "wan");
        bus.set_ignored_interfaces(vec!["wan".into()]);
        assert!(notification_ignored(
            fields.payload(),
            &bus.ignored_interfaces
        ));
        bus.set_ignored_interfaces(vec!["lan".into()]);
        assert!(!notification_ignored(
            fields.payload(),
            &bus.ignored_interfaces
        ));
        assert!(!notification_ignored(&[], &bus.ignored_interfaces));
        fields.reset();
        fields.msg_u32("interface", 1);
        assert!(!notification_ignored(
            fields.payload(),
            &bus.ignored_interfaces
        ));
    }

    #[test]
    fn refresh_and_full_request_burst_never_drop_replies_or_refresh() {
        let (mut bus, command_rx, events, wake) = test_bus_with_commands();
        for seq in 0..CAPACITY {
            let permit = acquire_permit(&bus.in_flight_calls).expect("permit within capacity");
            let call = Call {
                generation: 1,
                request: Request {
                    seq: seq as u16,
                    ..dummy_request("ipv6leases")
                },
                _permit: Some(permit),
            };
            assert!(emit(&events, &wake, Event::Request(call)).is_none());
        }
        assert!(acquire_permit(&bus.in_flight_calls).is_none());

        assert!(bus.refresh().is_ok());
        for _ in 0..CAPACITY {
            let Some(Event::Request(call)) = bus.try_event().unwrap() else {
                panic!("expected queued Event::Request");
            };
            assert!(bus.reply(call, Vec::new(), status::OK).is_ok());
        }
        assert!(bus.try_event().unwrap().is_none());
        assert!(bus.refresh().is_ok());
        assert!(bus.refresh_requested.load(Ordering::Acquire));

        // Permits stay held while all 8 replies sit in the command queue.
        assert!(acquire_permit(&bus.in_flight_calls).is_none());
        let first_reply = command_rx.try_recv().unwrap();
        drop(first_reply);
        assert!(acquire_permit(&bus.in_flight_calls).is_some());
    }

    #[test]
    fn refresh_does_not_consume_reply_queue_capacity() {
        let (bus, replies, _events, _wake) = test_bus_with_commands();
        bus.refresh().unwrap();
        for seq in 0..CAPACITY {
            let call = Call {
                generation: 1,
                request: Request {
                    seq: seq as u16,
                    ..dummy_request("ipv6leases")
                },
                _permit: None,
            };
            bus.reply(call, Vec::new(), status::OK)
                .expect("refresh must leave capacity for every accepted reply");
        }
        bus.refresh()
            .expect("refresh must survive a full reply queue");
        assert!(bus.refresh_requested.load(Ordering::Acquire));
        for seq in 0..CAPACITY {
            let reply = replies.try_recv().unwrap();
            assert_eq!(reply.call.request.seq, seq as u16);
            assert_eq!(reply.code, status::OK);
        }
        assert!(matches!(replies.try_recv(), Err(TryRecvError::Empty)));
    }

    #[test]
    fn dump_retains_only_typed_complete_interface_entries() {
        let data = owrt_ubus::json::parse(r#"{"interface":[{"interface":"lan","l3_device":"br-lan","up":true,"data":{}},{"interface":"wan","data":{}},{"interface":"bad"}]}"#).unwrap();
        let interfaces = parse_network_dump(&data).unwrap();
        assert_eq!(interfaces.len(), 2);
        assert_eq!(interfaces[0].device.as_deref(), Some("br-lan"));
        assert!(interfaces[0].up);
        assert!(parse_network_dump(&Json::Null).is_err());
    }
    #[test]
    fn absent_bus_does_not_block_owner_or_shutdown() {
        let started = Instant::now();
        let mut bus =
            Bus::start(Some(format!("/tmp/odhcpd-no-bus-{}", std::process::id()))).unwrap();
        assert!(bus.try_event().unwrap().is_none());
        bus.stop().unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    #[ignore = "requires OWRT_TEST_UBUSD pointing to a private stock ubusd launcher"]
    fn private_bus_recovers_objects_requests_and_latest_full_queue_snapshot() {
        use std::process::{Child, Command as ProcessCommand, Stdio};
        struct Fixture {
            child: Child,
            directory: std::path::PathBuf,
        }
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = self.child.kill();
                let _ = self.child.wait();
                let _ = std::fs::remove_dir_all(&self.directory);
            }
        }
        let launcher = std::env::var("OWRT_TEST_UBUSD").expect("stock ubusd launcher");
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("odhcpd-bus-test-{}-{unique}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let socket = directory.join("ubus.sock");
        let socket_text = socket.to_str().unwrap();
        let spawn = || {
            ProcessCommand::new(&launcher)
                .args(["-s", socket_text])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        };
        let mut fixture = Fixture {
            child: spawn(),
            directory,
        };
        let connect = || {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if let Ok(connection) =
                    Connection::connect_timeout(Some(socket_text), Duration::from_millis(100))
                {
                    break connection;
                }
                assert!(Instant::now() < deadline, "private ubusd did not start");
                thread::sleep(Duration::from_millis(5));
            }
        };
        fn serve(connection: &mut Connection, device: &str) -> bool {
            serve_delayed(connection, device, Duration::ZERO)
        }
        fn serve_delayed(connection: &mut Connection, device: &str, delay: Duration) -> bool {
            let mut served = false;
            while let Some(incoming) = connection.incoming_if_complete().unwrap() {
                if let Incoming::Invoke(request) = incoming {
                    assert_eq!(request.method, "dump");
                    let value = Json::Object(vec![(
                        "interface".into(),
                        Json::Array(vec![Json::Object(vec![
                            ("interface".into(), Json::Str("lan".into())),
                            ("l3_device".into(), Json::Str(device.into())),
                            ("up".into(), Json::Bool(true)),
                            ("data".into(), Json::Object(vec![])),
                        ])]),
                    )]);
                    let fields = owrt_ubus::convert::object_to_payload(&value);
                    // Functional fault injection: a provider takes longer than
                    // the short reply deadline, but within the full dump bound.
                    thread::sleep(delay);
                    connection
                        .reply_data_status(&request, &fields, status::OK)
                        .unwrap();
                    served = true;
                }
            }
            served
        }
        fn wait_network(bus: &mut Bus, netifd: &mut Connection, device: &str) -> u64 {
            wait_network_delayed(bus, netifd, device, Duration::ZERO)
        }
        fn wait_network_delayed(
            bus: &mut Bus,
            netifd: &mut Connection,
            device: &str,
            delay: Duration,
        ) -> u64 {
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                serve_delayed(netifd, device, delay);
                while let Some(event) = bus.try_event().unwrap() {
                    if let Event::Network {
                        generation,
                        interfaces,
                    } = event
                    {
                        if interfaces.first().and_then(|i| i.device.as_deref()) == Some(device) {
                            return generation;
                        }
                    }
                }
                assert!(
                    Instant::now() < deadline,
                    "latest network snapshot did not arrive"
                );
                thread::sleep(Duration::from_millis(2));
            }
        }
        let mut netifd = connect();
        let mut netifd_id = netifd
            .add_object("network.interface", &[("dump", &[])], 1000)
            .unwrap();
        let mut bus = Bus::start(Some(socket_text.into())).unwrap();
        let generation = wait_network(&mut bus, &mut netifd, "br-lan");
        assert!(generation > 0);
        let mut observer = connect();
        let entries = observer.lookup(Some("dhcp"), 1000).unwrap();
        let names: Vec<_> = blob::fields(&entries[0].signature)
            .map(|field| field.name.to_owned())
            .collect();
        assert_eq!(names, vec!["ipv6leases", "ipv6ra", "add_lease"]);

        // This is a scheduling invariant, not a performance threshold: a live
        // idle connection must not return from poll on a one-second timer.
        thread::sleep(Duration::from_millis(30));
        let idle_polls = bus.poll_returns.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(1200));
        assert_eq!(bus.poll_returns.load(Ordering::SeqCst), idle_polls);

        // An owner request is delivered unchanged, and its reply returns over
        // the worker connection rather than the owner's protocol poll loop.
        let mut caller = connect();
        let dhcp = caller.lookup_id("dhcp", 1000).unwrap();
        let request_thread = thread::spawn(move || caller.invoke(dhcp, "ipv6leases", &[], 3000));
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(Event::Request(call)) = bus.try_event().unwrap() {
                assert_eq!(call.generation, generation);
                assert_eq!(call.request.method, "ipv6leases");
                let fields = owrt_ubus::convert::object_to_payload(&Json::Object(vec![(
                    "device".into(),
                    Json::Object(vec![]),
                )]));
                bus.reply(call, fields, status::OK).unwrap();
                break;
            }
            assert!(Instant::now() < deadline, "owner did not receive request");
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(request_thread.join().unwrap().unwrap().status, status::OK);

        netifd.notify(netifd_id, "interface.update", &[]).unwrap();
        assert_eq!(
            wait_network_delayed(&mut bus, &mut netifd, "br-slow", Duration::from_millis(250)),
            generation
        );
        assert_eq!(observer.lookup_id("dhcp", 1000).unwrap(), dhcp);

        netifd.remove_object(netifd_id, 1000).unwrap();
        netifd_id = netifd
            .add_object("network.interface", &[("dump", &[])], 1000)
            .unwrap();
        assert_eq!(wait_network(&mut bus, &mut netifd, "br-new"), generation);

        // Leave the owner's bounded event queue undrained while enough dumps
        // complete to fill it; the final snapshot must be retried, not lost.
        for index in 0..(CAPACITY + 3) {
            netifd.notify(netifd_id, "interface.update", &[]).unwrap();
            let deadline = Instant::now() + Duration::from_secs(1);
            loop {
                if serve(&mut netifd, &format!("br-{index}")) {
                    break;
                }
                assert!(Instant::now() < deadline, "no subscribed dump");
                thread::sleep(Duration::from_millis(2));
            }
        }
        netifd.notify(netifd_id, "interface.update", &[]).unwrap();
        assert_eq!(wait_network(&mut bus, &mut netifd, "br-final"), generation);

        // Restart only this fixture's daemon. New connection-local IDs and
        // subscriptions must be established without restarting the Bus owner.
        fixture.child.kill().unwrap();
        fixture.child.wait().unwrap();
        fixture.child = spawn();
        drop(netifd);
        let mut netifd = connect();
        netifd
            .add_object("network.interface", &[("dump", &[])], 1000)
            .unwrap();
        assert!(wait_network(&mut bus, &mut netifd, "br-reconnected") > generation);
        let started = Instant::now();
        bus.stop().unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));

        // Exercise the actual subscriber dispatcher without scheduling guesses.
        // No socket I/O is needed for a no-reply notification, so inspect exactly
        // whether it requested a dump. Main dhcp calls and object events use
        // different object IDs and must not enter this filter.
        let stop = AtomicBool::new(false);
        let mut session = Session::connect(Some(socket_text), &stop).unwrap();
        let notification = |objid, method: &str, interface: Option<&str>| {
            let mut fields = owrt_ubus::BlobBuf::new();
            if let Some(name) = interface {
                fields.msg_string("interface", name);
            }
            Incoming::Invoke(Request {
                peer: 0,
                seq: 0,
                objid,
                method: method.into(),
                user: None,
                group: None,
                data: fields.into_payload(),
                fd: None,
                no_reply: true,
            })
        };
        bus.set_ignored_interfaces(vec!["wan".into()]);
        for (name, expected) in [
            (Some("wan"), false),
            (Some("lan"), true),
            (Some("unknown"), true),
            (None, true),
        ] {
            session.dump_needed = false;
            session
                .incoming(
                    notification(session.subscriber, "interface.update", name),
                    generation,
                    &stop,
                    &bus.ignored_interfaces,
                )
                .unwrap();
            assert_eq!(session.dump_needed, expected, "interface {name:?}");
        }
        bus.set_ignored_interfaces(Vec::new());
        session.dump_needed = false;
        session
            .incoming(
                notification(session.subscriber, "interface.update", Some("wan")),
                generation,
                &stop,
                &bus.ignored_interfaces,
            )
            .unwrap();
        assert!(session.dump_needed);
        bus.set_ignored_interfaces(vec!["network.interface".into(), "wan".into()]);
        let mut fields = owrt_ubus::BlobBuf::new();
        fields.msg_string("path", "network.interface");
        fields.msg_string("interface", "wan");
        let netifd_id = session.netifd.unwrap();
        session
            .connection
            .unsubscribe(session.subscriber, netifd_id, IO_MS)
            .unwrap();
        let event = Incoming::Invoke(Request {
            peer: 0,
            seq: 0,
            objid: session.events,
            method: "ubus.object.remove".into(),
            user: None,
            group: None,
            data: fields.into_payload(),
            fd: None,
            no_reply: true,
        });
        assert!(session.netifd.is_some());
        session
            .incoming(event, generation, &stop, &bus.ignored_interfaces)
            .unwrap();
        assert!(session.netifd.is_none());
        let mut fields = owrt_ubus::BlobBuf::new();
        fields.msg_string("path", "network.interface");
        fields.msg_string("interface", "wan");
        fields.msg_u32("id", netifd_id);
        let event = Incoming::Invoke(Request {
            peer: 0,
            seq: 0,
            objid: session.events,
            method: "ubus.object.add".into(),
            user: None,
            group: None,
            data: fields.into_payload(),
            fd: None,
            no_reply: true,
        });
        session
            .incoming(event, generation, &stop, &bus.ignored_interfaces)
            .unwrap();
        assert_eq!(session.netifd, Some(netifd_id));
        assert!(session.dump_needed);
        assert!(session
            .incoming(
                notification(session.dhcp, "ipv6leases", Some("wan")),
                generation,
                &stop,
                &bus.ignored_interfaces
            )
            .unwrap()
            .is_some());
    }
}
