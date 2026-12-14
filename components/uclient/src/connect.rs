//! Synchronous API over nonblocking sockets. Deadlines are absolute during
//! setup and headers; only delivered body bytes renew the idle deadline.
use super::{Error, Tls, Url, WINDOW};
use owrt_platform::unix::{PollFd, poll_once};
use owrt_ubus::sys::{POLLIN, POLLOUT};
use rustix::net::{self, AddressFamily, SocketFlags, SocketType};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::os::fd::AsRawFd;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

// Match the libubox usock limit and RFC 8305 stagger. Only cancellable
// requests pay periodic wakes while idle.
const CANDIDATES: usize = 8;
const STAGGER: Duration = Duration::from_millis(250);
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// Restrict candidates after system resolution. Dual tries IPv6 first.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Family {
    /// Alternate IPv6 and IPv4.
    #[default]
    Dual,
    /// IPv4 only.
    V4,
    /// IPv6 only.
    V6,
}

/// One-way cooperative cancellation. May be signalled from another thread.
/// DNS lookup and caller-provided blocking readers are not interruptible.
/// Kernel waits observe this within 50 ms plus scheduling delays.
#[derive(Default, Debug, Clone)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Permanently abort all operations using this token.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn check(cancel: Option<&Cancel>) -> io::Result<()> {
    if cancel.is_some_and(|c| c.0.load(Ordering::Relaxed)) {
        return Err(ErrorKind::ConnectionAborted.into());
    }
    Ok(())
}

fn wait(fds: &mut [PollFd], deadline: Instant, cancel: Option<&Cancel>) -> io::Result<()> {
    check(cancel)?;
    let mut left = deadline.saturating_duration_since(Instant::now());
    if cancel.is_some() {
        left = left.min(CANCEL_POLL);
    }
    let ms = left.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
    match poll_once(fds, ms) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::Interrupted => Ok(()),
        Err(e) => Err(e),
    }
}

fn watch(stream: &TcpStream, events: i16) -> PollFd {
    PollFd {
        fd: stream.as_raw_fd(),
        events,
        revents: 0,
    }
}

fn start(addr: SocketAddr) -> io::Result<TcpStream> {
    let af = if addr.is_ipv4() {
        AddressFamily::INET
    } else {
        AddressFamily::INET6
    };
    let fd = net::socket_with(
        af,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?;
    match net::connect(&fd, &addr) {
        Ok(()) | Err(rustix::io::Errno::INPROGRESS) => Ok(TcpStream::from(fd)),
        Err(err) => Err(err.into()),
    }
}

fn candidates(
    addresses: impl Iterator<Item = SocketAddr> + Clone,
    family: Family,
) -> impl Iterator<Item = SocketAddr> {
    let mut v6 = addresses
        .clone()
        .filter(move |a| family != Family::V4 && a.is_ipv6());
    let mut v4 = addresses.filter(move |a| family != Family::V6 && a.is_ipv4());
    let mut first_v6 = true;
    std::iter::from_fn(move || {
        let v6_first = first_v6;
        first_v6 = !first_v6;
        if v6_first {
            v6.next().or_else(|| v4.next())
        } else {
            v4.next().or_else(|| v6.next())
        }
    })
    .take(CANDIDATES)
}

fn race(
    url: &Url,
    family: Family,
    timeout: Duration,
    cancel: Option<&Cancel>,
) -> io::Result<TcpStream> {
    check(cancel)?;
    let addresses = (url.host(), url.port()).to_socket_addrs()?;
    // Clone only cursors, not the resolver's owning Vec::IntoIter.
    let mut order = candidates(addresses.as_slice().iter().copied(), family).peekable();
    let mut active = Vec::with_capacity(CANDIDATES);
    let mut polls = [PollFd::default(); CANDIDATES];
    let mut next = Instant::now();
    let deadline = next + timeout;
    let mut last = io::Error::from(ErrorKind::AddrNotAvailable);
    loop {
        check(cancel)?;
        let now = Instant::now();
        if now >= deadline {
            return Err(ErrorKind::TimedOut.into());
        }
        if active.is_empty() || now >= next {
            match order.next() {
                Some(addr) => match start(addr) {
                    Ok(stream) => {
                        active.push(stream);
                        next = if order.peek().is_some() {
                            (now + STAGGER).min(deadline)
                        } else {
                            deadline
                        };
                    }
                    Err(e) => {
                        last = e;
                        if order.peek().is_none() {
                            next = deadline;
                        }
                        continue;
                    }
                },
                None => return Err(last),
            }
        }
        let current = &mut polls[..active.len()];
        for (fd, stream) in current.iter_mut().zip(&active) {
            *fd = watch(stream, POLLOUT);
        }
        wait(current, next, cancel)?;
        for (index, fd) in current.iter().enumerate().rev() {
            if fd.revents == 0 {
                continue;
            }
            let stream = active.swap_remove(index);
            if let Some(error) = stream.take_error()? {
                last = error;
            } else if let Err(error) = stream.peer_addr() {
                last = error;
            } else {
                check(cancel)?;
                return Ok(stream); // RAII closes every losing candidate.
            }
        }
    }
}

struct Observer {
    tick: Instant,
    bytes: u64,
    emit: Box<dyn FnMut(u64)>,
}

pub(crate) struct Socket {
    stream: TcpStream,
    cancel: Option<Cancel>,
    timeout: Duration,
    deadline: Instant,
    observer: Option<Observer>,
    #[cfg(target_os = "linux")]
    ack_pending: bool,
}

impl Socket {
    fn wait_io(
        &mut self,
        events: i16,
        mut op: impl FnMut(&mut TcpStream) -> io::Result<usize>,
    ) -> io::Result<usize> {
        loop {
            check(self.cancel.as_ref())?;
            let now = Instant::now();
            if now >= self.deadline {
                return Err(ErrorKind::TimedOut.into());
            }
            let mut wake = self.deadline;
            if let Some(observer) = &mut self.observer {
                if now >= observer.tick {
                    (observer.emit)(observer.bytes);
                    observer.tick = now + Duration::from_secs(1);
                }
                wake = wake.min(observer.tick);
            }
            match op(&mut self.stream) {
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    // Hint only when more bytes are actually needed. Neither
                    // progress nor correctness depends on kernel support.
                    #[cfg(target_os = "linux")]
                    if events == POLLIN && std::mem::take(&mut self.ack_pending) {
                        use std::os::linux::net::TcpStreamExt;
                        let _ = self.stream.set_quickack(true);
                    }
                    wait(
                        &mut [watch(&self.stream, events)],
                        wake,
                        self.cancel.as_ref(),
                    )?;
                }
                result => return result,
            }
        }
    }
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.wait_io(POLLIN, |stream| stream.read(buf))
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.wait_io(POLLOUT, |stream| stream.write(buf))
    }

    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        // A TLS flight can contain several small records. The default
        // Write implementation sends just the first one; preserve the
        // flight instead of depending on TCP's delayed-ACK timer.
        self.wait_io(POLLOUT, |stream| stream.write_vectored(bufs))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// At most two layers: TLS to a configured HTTPS proxy, then TLS to the
// HTTPS origin through a CONNECT tunnel. No recursive redirect construction.
type Encrypted = Box<rustls::StreamOwned<rustls::ClientConnection, Wire>>;
pub(crate) enum Wire {
    Tcp(Socket),
    Secure(Encrypted),
}

impl Wire {
    pub(crate) fn connect(
        url: &Url,
        family: Family,
        timeout: Duration,
        cancel: Option<Cancel>,
    ) -> io::Result<Self> {
        let stream = race(url, family, timeout, cancel.as_ref())?;
        Ok(Self::Tcp(Socket {
            stream,
            cancel,
            timeout,
            deadline: Instant::now() + timeout,
            observer: None,
            #[cfg(target_os = "linux")]
            ack_pending: false,
        }))
    }

    pub(crate) fn encrypt(mut self, tls: &mut Tls, host: &str, proxy: bool) -> Result<Self, Error> {
        let mut connection = tls.connection(host, proxy)?;
        connection.set_buffer_limit(Some(2 * WINDOW));
        while connection.is_handshaking() {
            if let Err(err) = connection.complete_io(&mut self) {
                return Err(
                    match err
                        .get_ref()
                        .and_then(|e| e.downcast_ref::<rustls::Error>())
                    {
                        Some(
                            rustls::Error::InvalidCertificate(_)
                            | rustls::Error::NoCertificatesPresented
                            | rustls::Error::UnsupportedNameType,
                        ) => Error::Certificate,
                        _ => err.into(),
                    },
                );
            }
        }
        Ok(Self::Secure(Box::new(rustls::StreamOwned::new(
            connection, self,
        ))))
    }

    fn socket(&mut self) -> &mut Socket {
        match self {
            Self::Tcp(socket) => socket,
            Self::Secure(stream) => stream.sock.socket(),
        }
    }

    pub(crate) fn addresses(&mut self) -> io::Result<(SocketAddr, SocketAddr)> {
        let stream = &self.socket().stream;
        Ok((stream.local_addr()?, stream.peer_addr()?))
    }

    pub(crate) fn check_upload(&mut self) -> io::Result<()> {
        check(self.socket().cancel.as_ref())?;
        if Instant::now() >= self.socket().deadline {
            return Err(ErrorKind::TimedOut.into());
        }
        Ok(())
    }
}

// After the request's last byte there is no further application writer.
// rustls already lends its decrypted records via BufRead: allocate a
// separate receive window only on a plaintext connection.
pub(crate) enum Incoming {
    Plain(BufReader<Socket>),
    Secure(Encrypted),
}

impl From<Wire> for Incoming {
    fn from(value: Wire) -> Self {
        match value {
            Wire::Tcp(s) => Self::Plain(BufReader::with_capacity(WINDOW, s)),
            Wire::Secure(s) => Self::Secure(s),
        }
    }
}

impl Read for Incoming {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(data),
            Self::Secure(s) => s.read(data),
        }
    }
}

impl BufRead for Incoming {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        match self {
            Self::Plain(s) => s.fill_buf(),
            Self::Secure(s) => s.fill_buf(),
        }
    }
    fn consume(&mut self, n: usize) {
        match self {
            Self::Plain(s) => s.consume(n),
            Self::Secure(s) => s.consume(n),
        }
    }
}

// One downward crossing per fixed-length body, regardless of partial
// consumption. Timed independently against 16/32 KiB and no hint; see
// docs/reviews/native-uclient. This is not a buffer size or a TCP MSS.
#[cfg(target_os = "linux")]
fn enters_tail(delivered: usize, left: u64) -> bool {
    const TAIL: u64 = 64 * 1024;
    left <= TAIL && left.saturating_add(delivered as u64) > TAIL
}

impl Incoming {
    #[cfg(target_os = "linux")]
    pub(crate) fn fixed_progress(&mut self, delivered: usize, left: u64) {
        // A final TLS fragment can stall behind an outstanding ACK.
        // Leave plaintext, small responses and ordinary waits untouched.
        if enters_tail(delivered, left)
            && let Self::Secure(s) = self
        {
            s.sock.socket().ack_pending = true;
        }
    }

    fn socket(&mut self) -> &mut Socket {
        match self {
            Self::Plain(s) => s.get_mut(),
            Self::Secure(s) => s.sock.socket(),
        }
    }

    pub(crate) fn check_cancel(&mut self) -> io::Result<()> {
        check(self.socket().cancel.as_ref())
    }

    pub(crate) fn start_body(&mut self) {
        let socket = self.socket();
        socket.deadline = Instant::now() + socket.timeout;
    }

    pub(crate) fn observe(&mut self, emit: Box<dyn FnMut(u64)>) {
        self.socket().observer = Some(Observer {
            tick: Instant::now() + Duration::from_secs(1),
            bytes: 0,
            emit,
        });
    }

    pub(crate) fn delivered(&mut self, n: usize) {
        if n != 0 {
            self.start_body();
        }
        if let Some(observer) = &mut self.socket().observer {
            observer.bytes = observer.bytes.saturating_add(n as u64);
            if n == 0 {
                (observer.emit)(observer.bytes);
            }
        }
    }
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.read(buf),
            Self::Secure(s) => s.read(buf),
        }
    }
}

impl Write for Wire {
    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.write_vectored(bufs),
            Self::Secure(s) => s.write_vectored(bufs),
        }
    }

    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.write(buf),
            Self::Secure(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.flush(),
            Self::Secure(s) => s.flush(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn at_most_one_ack_hint_per_large_fixed_body() {
        for size in [0_u64, 1, 65_535, 65_536, 65_537, 131_072, 1_048_576] {
            for step in [1, 257, 4096, WINDOW as u64] {
                let mut left = size;
                let mut crossings = 0;
                while left > step {
                    left -= step;
                    crossings += usize::from(enters_tail(step as usize, left));
                }
                assert_eq!(crossings, usize::from(size > 65_536));
            }
        }
        assert!(!enters_tail(0, 65_536));
        assert!(!enters_tail(1, u64::MAX - 1));
    }

    #[test]
    fn candidate_family_interleaving_and_cap() {
        for v4 in 0..=10 {
            for v6 in 0..=10 {
                let addresses = (0..v4)
                    .map(|i| SocketAddr::from(([127, 0, 0, 1], i)))
                    .chain((0..v6).map(|i| SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, i))));
                for family in [Family::Dual, Family::V4, Family::V6] {
                    let actual: Vec<_> = candidates(addresses.clone(), family).collect();
                    let mut expected = Vec::new();
                    for i in 0..v4.max(v6) {
                        if family != Family::V4 && i < v6 {
                            expected.push((true, i));
                        }
                        if family != Family::V6 && i < v4 {
                            expected.push((false, i));
                        }
                    }
                    expected.truncate(8);
                    assert_eq!(
                        actual
                            .iter()
                            .map(|a| (a.is_ipv6(), a.port()))
                            .collect::<Vec<_>>(),
                        expected
                    );
                }
            }
        }
    }
}
