//! One bounded, reusable receive window. Header ranges refer to a single
//! byte arena. No UTF-8 conversion of unknown metadata or response bodies.
use super::{
    HEAD, Method, Url,
    connect::{Incoming, Wire},
    field_value,
};
use std::io::{self, BufRead, ErrorKind, Read};
use std::net::SocketAddr;
use std::num::NonZeroU64;
use std::ops::Range;

// Field count limits the range index independently of the wire-byte bound.
// The line budget also applies to chunk extensions and discarded trailers.
const FIELD_LIMIT: usize = 256;
const LINE: usize = 8 * 1024;
const INTERIM_LIMIT: usize = 8;

fn invalid() -> io::Error {
    ErrorKind::InvalidData.into()
}
fn truncated() -> io::Error {
    ErrorKind::UnexpectedEof.into()
}

fn line(input: &mut impl BufRead, out: &mut Vec<u8>, budget: usize) -> io::Result<Range<usize>> {
    let start = out.len();
    let n = input.take(budget.min(LINE) as u64).read_until(b'\n', out)?;
    if n == 0 {
        return Err(truncated());
    }
    if !out[start..].ends_with(b"\r\n") {
        return Err(invalid());
    }
    Ok(start..out.len() - 2)
}

fn token(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_\x60|~".contains(&byte)
}

fn field(bytes: &[u8]) -> io::Result<(&[u8], &[u8])> {
    let sep = bytes.iter().position(|&b| b == b':').ok_or_else(invalid)?;
    let name = &bytes[..sep];
    let value = &bytes[sep + 1..];
    if name.is_empty() || !name.iter().copied().all(token) || !field_value(value) {
        return Err(invalid());
    }
    Ok((name, value.trim_ascii()))
}

pub(crate) fn decimal(data: &[u8]) -> Option<u64> {
    if !data.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(data).ok()?.parse().ok()
}

struct Field {
    name: Range<usize>,
    value: Range<usize>,
}

pub(crate) struct Head {
    pub(crate) status: u16,
    raw: Vec<u8>,
    fields: Vec<Field>,
    length: Option<u64>,
    chunked: bool,
}

impl Head {
    pub(crate) fn read(input: &mut impl BufRead) -> io::Result<Self> {
        let mut head = Self {
            status: 0,
            raw: Vec::with_capacity(1024),
            fields: Vec::new(),
            length: None,
            chunked: false,
        };
        // One total budget, not an unbounded allocation per interim reply.
        for _ in 0..=INTERIM_LIMIT {
            let status = head.line(input)?;
            let row = &head.raw[status];
            if !(row.starts_with(b"HTTP/1.1 ") || row.starts_with(b"HTTP/1.0 "))
                || !field_value(row)
                || !matches!(row.get(12), Some(b' ') | None)
            {
                return Err(invalid());
            }
            head.status = row
                .get(9..12)
                .and_then(decimal)
                .filter(|s| (100..600).contains(s) && *s != 101)
                .ok_or_else(invalid)? as u16;
            head.fields.clear();
            loop {
                let range = head.line(input)?;
                if range.is_empty() {
                    break;
                }
                if head.fields.len() == FIELD_LIMIT {
                    return Err(invalid());
                }
                let row = &head.raw[range.clone()];
                let (name, value) = field(row)?;
                if name.eq_ignore_ascii_case(b"content-length") {
                    let n = decimal(value).ok_or_else(invalid)?;
                    if head.chunked || head.length.replace(n).is_some_and(|prev| prev != n) {
                        return Err(invalid());
                    }
                } else if name.eq_ignore_ascii_case(b"transfer-encoding") {
                    if head.chunked
                        || head.length.is_some()
                        || !value.eq_ignore_ascii_case(b"chunked")
                    {
                        return Err(invalid());
                    }
                    head.chunked = true;
                }
                head.fields.push(Field {
                    name: range.start..range.start + name.len(),
                    value: range.start + name.len() + 1..range.end,
                });
            }
            if head.status >= 200 {
                return Ok(head);
            }
            if head.length.is_some() || head.chunked {
                return Err(invalid());
            }
        }
        Err(invalid())
    }

    fn line(&mut self, input: &mut impl BufRead) -> io::Result<Range<usize>> {
        let remaining = HEAD - self.raw.len();
        line(input, &mut self.raw, remaining)
    }

    fn framing(&self, method: Method) -> State {
        if method == Method::Head || matches!(self.status, 204 | 304) || self.length == Some(0) {
            State::Done
        } else if self.chunked {
            State::Size
        } else if let Some(length) = self.length {
            State::Fixed(length)
        } else {
            // Like uclient-fetch, deliver bytes but never certify completion
            // of an unframed download on a bare transport close.
            State::Unframed
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Fixed(u64),
    Unframed,
    Size,
    Chunk(u64),
    CrLf,
    Done,
    Failed,
}

struct Body<R> {
    input: R,
    state: State,
    scratch: Vec<u8>,
    offered: usize,
}

impl<R: BufRead> Body<R> {
    fn new(input: R, state: State) -> Self {
        Self {
            input,
            state,
            scratch: Vec::new(),
            offered: 0,
        }
    }

    fn chunk_size(&mut self) -> io::Result<State> {
        self.scratch.clear();
        let range = line(&mut self.input, &mut self.scratch, LINE)?;
        let bytes = &self.scratch[range];
        if !field_value(bytes) {
            return Err(invalid());
        }
        let digits = bytes
            .split(|&b| b == b';')
            .next()
            .unwrap_or(&[])
            .trim_ascii_end();
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return Err(invalid());
        }
        let size = u64::from_str_radix(std::str::from_utf8(digits).map_err(|_| invalid())?, 16)
            .map_err(|_| invalid())?;
        if size > 0 {
            return Ok(State::Chunk(size));
        }
        let mut remaining = HEAD;
        for _ in 0..=FIELD_LIMIT {
            self.scratch.clear();
            let range = line(&mut self.input, &mut self.scratch, remaining)?;
            if range.is_empty() {
                return Ok(State::Done);
            }
            remaining -= self.scratch.len();
            let (name, _) = field(&self.scratch[range])?;
            if name.eq_ignore_ascii_case(b"transfer-encoding")
                || name.eq_ignore_ascii_case(b"content-length")
            {
                return Err(invalid());
            }
        }
        Err(invalid())
    }
}

fn copy_from_window(input: &mut impl BufRead, dest: &mut [u8]) -> io::Result<usize> {
    if dest.is_empty() {
        return Ok(0);
    }
    let count = input.fill_buf()?.read(dest)?;
    input.consume(count);
    Ok(count)
}

impl<R: BufRead> Read for Body<R> {
    fn read(&mut self, dest: &mut [u8]) -> io::Result<usize> {
        copy_from_window(self, dest)
    }
}

impl<R: BufRead> BufRead for Body<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        loop {
            // Commit the borrowed window only after every framing check.
            // Any early error (including partial CRLF/size reads) is terminal.
            let state = std::mem::replace(&mut self.state, State::Failed);
            let limit = match state {
                State::Done => {
                    self.state = State::Done;
                    return Ok(&[]);
                }
                State::Failed => return Err(invalid()),
                State::Size => {
                    self.state = self.chunk_size()?;
                    continue;
                }
                State::CrLf => {
                    let mut crlf = [0; 2];
                    self.input.read_exact(&mut crlf)?;
                    if crlf != *b"\r\n" {
                        return Err(invalid());
                    }
                    self.state = State::Size;
                    continue;
                }
                State::Fixed(left) | State::Chunk(left) => left,
                State::Unframed => u64::MAX,
            };
            let data = self.input.fill_buf()?;
            if data.is_empty() {
                return Err(truncated());
            }
            self.offered = limit.min(data.len() as u64) as usize;
            self.state = state;
            return Ok(&data[..self.offered]);
        }
    }

    fn consume(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        // A caller exceeding its lease cannot consume framing bytes or
        // advance a fixed body into a subsequent response.
        if n > self.offered {
            self.state = State::Failed;
            return;
        }
        let count = n as u64;
        self.state = match self.state {
            State::Fixed(left) if left == count => State::Done,
            State::Fixed(left) => State::Fixed(left - count),
            State::Chunk(left) if left == count => State::CrLf,
            State::Chunk(left) => State::Chunk(left - count),
            State::Unframed => State::Unframed,
            _ => {
                self.state = State::Failed;
                return;
            }
        };
        self.input.consume(n);
        self.offered -= n;
    }
}

/// A final response, including non-success status codes. Read to a clean EOF
/// to validate body framing; a short body returns UnexpectedEof, never Ok(0).
/// Dropping the reader cancels the transfer and closes the socket.
pub struct Response {
    // Metadata of the actual request on this hop, not the initial CLI intent.
    pub(crate) sent_method: Method,
    pub(crate) resume_from: Option<NonZeroU64>,
    url: Url,
    head: Head,
    body: Body<Incoming>,
    remote: SocketAddr,
    local: SocketAddr,
}

impl Response {
    pub(crate) fn receive(
        url: Url,
        method: Method,
        resume_from: Option<NonZeroU64>,
        wire: Wire,
        (local, remote): (SocketAddr, SocketAddr),
    ) -> io::Result<Self> {
        let mut input = Incoming::from(wire);
        let head = Head::read(&mut input)?;
        input.start_body();
        let body = Body::new(input, head.framing(method));
        Ok(Self {
            sent_method: method,
            resume_from,
            url,
            head,
            body,
            remote,
            local,
        })
    }

    pub(crate) fn into_url(self) -> Url {
        self.url
    }

    /// Final response status.
    pub fn status(&self) -> u16 {
        self.head.status
    }

    /// The last URL reached, after redirect policy.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// TCP peer, i.e. the selected proxy when present.
    pub fn remote_addr(&self) -> SocketAddr {
        self.remote
    }

    /// Local TCP endpoint.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// Declared entity length. Not a guarantee of body completeness.
    pub fn content_length(&self) -> Option<u64> {
        self.head.length
    }

    /// Ordered, case-insensitive lookup, including duplicate fields.
    pub fn values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a [u8]> {
        self.fields()
            .filter(move |(key, _)| key.eq_ignore_ascii_case(name.as_bytes()))
            .map(|(_, value)| value)
    }

    /// All fields in wire order without the status line or trailers.
    pub fn fields(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.head.fields.iter().map(|f| {
            (
                &self.head.raw[f.name.clone()],
                self.head.raw[f.value.clone()].trim_ascii(),
            )
        })
    }

    pub(crate) fn observe(&mut self, progress: Box<dyn FnMut(u64)>) {
        self.body.input.observe(progress);
    }

    pub(crate) fn finish_progress(&mut self) {
        self.body.input.delivered(0);
    }
}

impl Read for Response {
    fn read(&mut self, dest: &mut [u8]) -> io::Result<usize> {
        copy_from_window(self, dest)
    }
}

/// Borrow a de-framed receive window. Repeated fill_buf calls do not
/// advance the stream. As with other BufRead implementations consume
/// must not exceed the offered bytes; doing so poisons this response.
impl BufRead for Response {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.body.state != State::Done
            && let Err(error) = self.body.input.check_cancel()
        {
            self.body.state = State::Failed;
            return Err(error);
        }
        self.body.fill_buf()
    }

    fn consume(&mut self, n: usize) {
        self.body.consume(n);
        if n > 0 && self.body.state != State::Failed {
            self.body.input.delivered(n);
            #[cfg(target_os = "linux")]
            if let State::Fixed(left) = self.body.state {
                self.body.input.fixed_progress(n, left);
            }
        }
    }
}

#[cfg(test)]
#[path = "framing_tests.rs"]
mod tests;
