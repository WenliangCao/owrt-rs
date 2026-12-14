//! Request serialization, CONNECT, one-shot authentication and redirects.
//! No request may silently acquire an implicit retransmission after I/O.
use super::{
    Cancel, Error, Family, HEAD, Response, Scheme, Tls, Url, WINDOW, auth, connect::Wire,
    field_value, response::Head,
};
use std::io::{self, BufReader, Read, Write};
use std::net::SocketAddr;
use std::num::NonZeroU64;
use std::time::Duration;

/// Closed method set of OpenWrt libuclient.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    /// GET
    Get,
    /// HEAD
    Head,
    /// OPTIONS
    Options,
    /// POST
    Post,
    /// PUT
    Put,
    /// DELETE
    Delete,
    /// COPY
    Copy,
    /// LOCK
    Lock,
    /// MKCOL
    Mkcol,
    /// MOVE
    Move,
    /// PROPFIND
    Propfind,
    /// PROPPATCH
    Proppatch,
    /// UNLOCK
    Unlock,
}

impl Method {
    /// Parse the exact case-sensitive method token.
    pub fn parse(token: &str) -> Option<Self> {
        use Method::*;
        [
            Get, Head, Options, Post, Put, Delete, Copy, Lock, Mkcol, Move, Propfind, Proppatch,
            Unlock,
        ]
        .into_iter()
        .find(|m| m.name() == token)
    }

    /// The HTTP wire token.
    pub fn name(self) -> &'static str {
        use Method::*;
        match self {
            Get => "GET",
            Head => "HEAD",
            Options => "OPTIONS",
            Post => "POST",
            Put => "PUT",
            Delete => "DELETE",
            Copy => "COPY",
            Lock => "LOCK",
            Mkcol => "MKCOL",
            Move => "MOVE",
            Propfind => "PROPFIND",
            Proppatch => "PROPPATCH",
            Unlock => "UNLOCK",
        }
    }

    fn chunked(self) -> bool {
        use Method::*;
        match self {
            Post | Put | Delete | Propfind | Proppatch | Lock | Mkcol => true,
            Get | Head | Options | Copy | Move | Unlock => false,
        }
    }
}

/// A request owns its URL and validated header bytes. An optional upload
/// borrows a reader only until execute returns; it cannot outlive or be
/// reused by the response. No generated User-Agent in the library.
pub struct Request<'a> {
    method: Method,
    url: Url,
    fields: Vec<u8>,
    authorization: bool,
    resume_from: Option<NonZeroU64>,
    proxy_authorization: Option<Vec<u8>>,
    upload: Option<&'a mut dyn Read>,
}

impl<'a> Request<'a> {
    /// Build a request with no ambient credentials or user headers.
    pub fn new(method: Method, url: Url) -> Self {
        Self {
            method,
            url,
            fields: Vec::new(),
            authorization: false,
            resume_from: None,
            proxy_authorization: None,
            upload: None,
        }
    }

    /// Supply credentials for the initial origin. Explicit URL credentials
    /// take precedence. No pre-emptive origin authentication.
    pub fn credentials(&mut self, user: &[u8], password: &[u8]) -> Result<(), Error> {
        if user.contains(&b':')
            || user.is_empty()
            || !field_value(user)
            || !field_value(password)
            || user.len().saturating_add(password.len()) >= HEAD
        {
            return Err(Error::Authentication);
        }
        self.url
            .credentials
            .get_or_insert_with(|| [user, b":", password].concat());
        Ok(())
    }

    /// Append one ordered field. Host and framing belong to the transport;
    /// Proxy-Authorization is used only on the hop to a proxy.
    pub fn header(&mut self, name: &str, value: &[u8]) -> Result<(), Error> {
        if !valid_header(name.as_bytes(), value)
            || name.len().saturating_add(value.len()) > HEAD
            || self.fields.len() + name.len() + value.len() + 4 > HEAD
        {
            return Err(Error::Request);
        }
        if name.eq_ignore_ascii_case("proxy-authorization") {
            self.proxy_authorization = Some(value.to_vec());
        } else {
            self.authorization |= name.eq_ignore_ascii_case("authorization");
            field(&mut self.fields, name, value);
        }
        Ok(())
    }

    // Only the automatically generated, file-backed Range grants permission
    // to continue a download. A caller-supplied header is not such a grant.
    pub(crate) fn resume_from(&mut self, start: NonZeroU64) -> Result<(), Error> {
        self.header("Range", format!("bytes={start}-").as_bytes())?;
        self.resume_from = Some(start);
        Ok(())
    }

    /// Attach the only upload. No buffering of the whole entity, rewinding
    /// or re-reading on redirects. See Client::execute for retry behavior.
    pub fn upload(&mut self, body: &'a mut dyn Read) -> Result<(), Error> {
        if !self.method.chunked() || self.upload.is_some() {
            return Err(Error::Request);
        }
        self.upload = Some(body);
        Ok(())
    }

    fn render(
        &self,
        target: &str,
        proxy: Option<&[u8]>,
        challenge: Option<&[u8]>,
    ) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::with_capacity(target.len() + self.fields.len() + 128);
        write!(
            bytes,
            "{} {} HTTP/1.1\r\nHost: {}\r\n",
            self.method.name(),
            target,
            self.url.authority(false)
        )?;
        bytes.extend_from_slice(&self.fields);
        if self.method.chunked() {
            bytes.extend_from_slice(b"Transfer-Encoding: chunked\r\n");
        }
        if let Some(value) = proxy {
            field(&mut bytes, "Proxy-Authorization", value);
        }
        if let Some(value) = challenge {
            field(&mut bytes, "Authorization", value);
        }
        bytes.extend_from_slice(b"\r\n");
        if bytes.len() > HEAD {
            return Err(Error::Request);
        }
        Ok(bytes)
    }
}

pub(crate) fn valid_header(name: &[u8], value: &[u8]) -> bool {
    ![b"host".as_slice(), b"transfer-encoding", b"content-length"]
        .iter()
        .any(|key| name.eq_ignore_ascii_case(key))
        && name.first().is_some_and(u8::is_ascii_alphabetic)
        && name.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'-')
        && field_value(value)
}

fn field(out: &mut Vec<u8>, name: &str, value: &[u8]) {
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b": ");
    out.extend_from_slice(value);
    out.extend_from_slice(b"\r\n");
}

/// Observable transaction boundaries. The URL can contain private data.
pub enum Event<'a> {
    /// TCP peer selected. No TLS identity is asserted at this point.
    Connected(SocketAddr),
    /// TLS handshake completed.
    Encrypted,
    /// A redirect was accepted before connecting to its destination.
    Redirect(&'a Url),
}

/// A small reusable configuration and TLS cache. Each execute call owns
/// fresh sockets, body state and credentials. No connection pool or daemon.
pub struct Client {
    /// Independent TLS trust and cipher policy.
    pub tls: Tls,
    /// Address selection for direct connections and proxies.
    pub family: Family,
    /// Separate connect and request deadlines, then an idle read timeout.
    /// Must be positive and fit in a signed 32-bit millisecond interval.
    pub timeout: Duration,
    /// Number of automatic redirects, 0 to inspect the first response.
    pub redirects: u8,
    /// Optional one-way cancellation for current and subsequent requests.
    pub cancel: Option<Cancel>,
    /// Optional forward proxy for HTTP URLs.
    pub http_proxy: Option<Url>,
    /// Optional CONNECT proxy for HTTPS URLs.
    pub https_proxy: Option<Url>,
}

impl Default for Client {
    fn default() -> Self {
        Self {
            tls: Tls::default(),
            family: Family::Dual,
            timeout: Duration::from_secs(30),
            redirects: 10,
            cancel: None,
            http_proxy: None,
            https_proxy: None,
        }
    }
}

impl Client {
    /// Send the request and return the final streaming response, including
    /// HTTP errors. Retry only one bodyless origin challenge per hop. The
    /// uploader is consumed once. As in uclient, a 303 except HEAD becomes
    /// GET; other redirects keep the method without replaying payload.
    pub fn execute(&mut self, request: Request<'_>) -> Result<Response, Error> {
        self.execute_with(request, |_| {})
    }

    /// Like execute, with synchronous transaction boundary notifications.
    pub fn execute_with(
        &mut self,
        mut request: Request<'_>,
        mut event: impl FnMut(Event<'_>),
    ) -> Result<Response, Error> {
        if self.timeout.is_zero() || self.timeout > Duration::from_millis(i32::MAX as u64) {
            return Err(Error::Request);
        }
        let mut redirects = self.redirects;
        let mut authorization = None;
        loop {
            let origin = &request.url;
            let proxy = match origin.scheme() {
                Scheme::Http => self.http_proxy.as_ref(),
                Scheme::Https => self.https_proxy.as_ref(),
            };
            let endpoint = proxy.unwrap_or(origin);
            let proxy_auth = match proxy {
                None => None,
                Some(_) if request.proxy_authorization.is_some() => {
                    request.proxy_authorization.clone()
                }
                Some(proxy) => proxy.credentials.as_deref().map(auth::basic).transpose()?,
            };
            let tunnel = proxy.is_some() && origin.scheme() == Scheme::Https;
            let proxy_target = (proxy.is_some() && !tunnel).then(|| {
                format!(
                    "{}{}{}",
                    origin.scheme().prefix(),
                    origin.authority(false),
                    origin.target()
                )
            });
            let target = proxy_target.as_deref().unwrap_or_else(|| origin.target());
            let forward_auth = if tunnel { None } else { proxy_auth.as_deref() };
            let header = request.render(target, forward_auth, authorization.as_deref())?;
            let mut wire = Wire::connect(endpoint, self.family, self.timeout, self.cancel.clone())?;
            let endpoints = wire.addresses()?;
            event(Event::Connected(endpoints.1));
            if let Some(proxy) = proxy
                && proxy.scheme() == Scheme::Https
            {
                wire = wire.encrypt(&mut self.tls, proxy.host(), true)?;
                event(Event::Encrypted);
            }
            if tunnel {
                connect_tunnel(&mut wire, origin, proxy_auth.as_deref())?;
            }
            if origin.scheme() == Scheme::Https {
                wire = wire.encrypt(&mut self.tls, origin.host(), false)?;
                event(Event::Encrypted);
            }
            wire.write_all(&header)?;
            if request.method.chunked() {
                if let Some(body) = request.upload.take() {
                    send_body(body, &mut wire, Wire::check_upload)?;
                }
                wire.write_all(b"0\r\n\r\n")?;
            }
            wire.flush()?;
            let response = Response::receive(
                request.url,
                request.method,
                request.resume_from,
                wire,
                endpoints,
            )?;
            let origin = response.url();
            if response.status() == 401
                && !request.method.chunked()
                && !request.authorization
                && authorization.is_none()
                && let Some(auth) = auth::challenge(
                    &response,
                    request.method,
                    proxy_target
                        .as_deref()
                        .unwrap_or_else(|| origin.target())
                        .as_bytes(),
                )?
            {
                request.url = response.into_url();
                authorization = Some(auth);
                continue;
            }

            if redirects == 0 || !matches!(response.status(), 301 | 302 | 303 | 307 | 308) {
                return Ok(response);
            }
            let mut locations = response.values("location");
            let Some(location) = locations.next() else {
                drop(locations);
                return Ok(response);
            };
            if locations.next().is_some() {
                return Err(Error::Redirect);
            }
            let next =
                origin.redirect(std::str::from_utf8(location).map_err(|_| Error::Redirect)?)?;
            if response.status() == 303 && request.method != Method::Head {
                request.method = Method::Get;
            }
            if origin.same_origin(&next) {
                request.url = next;
            } else {
                // A new origin inherits the method only. Drop the fields and
                // the resume grant together, even on an A -> B -> A route.
                request = Request::new(request.method, next);
            }
            authorization = None;
            redirects -= 1;
            event(Event::Redirect(&request.url));
        }
    }
}

fn connect_tunnel(wire: &mut Wire, origin: &Url, proxy_auth: Option<&[u8]>) -> Result<(), Error> {
    let host = origin.authority(true);
    let mut request = format!("CONNECT {host} HTTP/1.1\r\nHost: {host}\r\n").into_bytes();
    if let Some(value) = proxy_auth {
        field(&mut request, "Proxy-Authorization", value);
    }
    request.extend_from_slice(b"\r\n");
    if request.len() > HEAD {
        return Err(Error::Request);
    }
    wire.write_all(&request)?;
    wire.flush()?;
    let mut input = BufReader::new(wire);
    let reply = Head::read(&mut input)?;
    // No origin bytes may precede the client's TLS ClientHello.
    if !(200..300).contains(&reply.status) || !input.buffer().is_empty() {
        return Err(Error::Proxy);
    }
    Ok(())
}

fn send_body<W: Write>(
    body: &mut dyn Read,
    out: &mut W,
    mut check: impl FnMut(&mut W) -> io::Result<()>,
) -> io::Result<()> {
    // Read straight into the chunk frame. Six leading bytes hold up to
    // four hex digits and CRLF; two trailing bytes terminate the chunk.
    const _: () = assert!(WINDOW <= u16::MAX as usize);
    let mut frame = [0; WINDOW + 8];
    frame[4..6].copy_from_slice(b"\r\n");
    loop {
        // A caller may return Interrupted indefinitely without ever
        // reaching write_all. Check the same budget before every read.
        check(out)?;
        let n = match body.read(&mut frame[6..6 + WINDOW]) {
            Ok(0) => return Ok(()),
            Ok(n) if n <= WINDOW => n,
            Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let mut start = 4;
        let mut remain = n;
        while remain != 0 {
            start -= 1;
            frame[start] = b"0123456789ABCDEF"[remain & 15];
            remain >>= 4;
        }
        frame[n + 6..n + 8].copy_from_slice(b"\r\n");
        out.write_all(&frame[start..n + 8])?;
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct ShortWrites(Vec<u8>);

    impl Write for ShortWrites {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            let n = 3.min(data.len());
            self.0.extend_from_slice(&data[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn upload_window_edges_and_short_writes() {
        for size in [
            0,
            1,
            15,
            16,
            255,
            256,
            WINDOW - 1,
            WINDOW,
            WINDOW + 1,
            2 * WINDOW + 5,
        ] {
            let bytes = vec![b'X'; size];
            let mut out = ShortWrites::default();
            send_body(&mut bytes.as_slice(), &mut out, |_| Ok(())).unwrap();
            let expected: String = bytes
                .chunks(WINDOW)
                .map(|p| format!("{:X}\r\n{}\r\n", p.len(), "X".repeat(p.len())))
                .collect();
            assert_eq!(out.0, expected.as_bytes());
        }
    }

    #[test]
    fn interrupted_upload_still_observes_cancellation_and_deadline() {
        struct Busy(usize);
        impl Read for Busy {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                self.0 += 1;
                assert!(self.0 <= 3, "missing per-read budget check");
                Err(io::ErrorKind::Interrupted.into())
            }
        }
        for kind in [io::ErrorKind::TimedOut, io::ErrorKind::ConnectionAborted] {
            let mut caller = Busy(0);
            let mut attempts = 0;
            let mut out = Vec::new();
            let result = send_body(&mut caller, &mut out, |_| {
                attempts += 1;
                if attempts == 4 {
                    Err(kind.into())
                } else {
                    Ok(())
                }
            });
            assert_eq!(result.unwrap_err().kind(), kind);
            assert_eq!(caller.0, 3);
            assert!(out.is_empty());
        }
    }

    #[test]
    fn interrupted_reader_retries_but_io_failure_is_not_an_upload_terminator() {
        struct FailAfter(u8);
        impl Read for FailAfter {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.0 += 1;
                match self.0 {
                    1 => Err(io::ErrorKind::Interrupted.into()),
                    2 => {
                        buf[0] = 42;
                        Ok(1)
                    }
                    _ => Err(io::ErrorKind::BrokenPipe.into()),
                }
            }
        }
        let mut out = Vec::new();
        assert_eq!(
            send_body(&mut FailAfter(0), &mut out, |_| Ok(()))
                .unwrap_err()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(out, b"1\r\n*\r\n");
    }
}
