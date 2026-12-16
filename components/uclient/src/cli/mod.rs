//! OpenWrt uclient-fetch / wget frontend. Separately callable without
//! changing the working directory or installing signal handlers.
mod options;
mod output;
mod progress;

use super::{Client, Error, Event, Family, Method, Request, Response, Url, request, response};
use options::{Options, Upload};
use output::{Existing, Sink};
use std::fs::File;
use std::io::{self, BufRead, Write};
use std::num::NonZeroU64;

enum Failure {
    Open(io::Error),
    Write(io::Error),
    Request(Error),
    Http(u16),
    Resume,
    Short,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Request(error)
    }
}

impl Failure {
    fn status(&self) -> i32 {
        match self {
            Self::Request(Error::Url | Error::Ciphers) => 1,
            Self::Write(_) => 2,
            Self::Open(_) => 3,
            Self::Request(Error::Certificate(_)) => 5,
            Self::Http(_)
            | Self::Resume
            | Self::Request(Error::Redirect | Error::Authentication) => 8,
            Self::Short | Self::Request(_) => 4,
        }
    }

    fn print(&self) -> io::Result<()> {
        let mut err = io::stderr().lock();
        let os = |e: &io::Error| {
            e.raw_os_error()
                .map(owrt_platform::unix::error_text)
                .unwrap_or_else(|| e.kind().to_string())
        };
        match self {
            Self::Open(e) => writeln!(err, "Cannot open output file: {}", os(e)),
            Self::Write(e) => writeln!(err, "Write to output file failed: {}", os(e)),
            Self::Request(Error::Url) => writeln!(err, "Failed to allocate uclient context"),
            Self::Request(e) => writeln!(err, "Connection error: {e}"),
            Self::Http(status) => writeln!(err, "HTTP error {status}"),
            Self::Resume => writeln!(err, "Invalid or inconsistent partial content"),
            Self::Short => writeln!(err, "Connection reset prematurely"),
        }
    }
}

fn display(value: &str) -> &str {
    if value.contains(['?', ';']) || value.chars().any(char::is_control) {
        "[redacted]"
    } else {
        value
    }
}

fn send(
    options: &mut Options<'_>,
    url: Url,
    range: Option<NonZeroU64>,
) -> Result<Response, Failure> {
    let mut file;
    let mut bytes;
    let mut request = options.request(url, range)?;
    match options.upload {
        Some(Upload::Bytes(value)) => {
            bytes = value;
            request.upload(&mut bytes)?;
        }
        Some(Upload::File(path)) => {
            file = File::open(options.directory.join(path)).map_err(Error::from)?;
            request.upload(&mut file)?;
        }
        None => (),
    }
    let mut connected = false;
    Ok(options.client.execute_with(request, |event| {
        if options.quiet {
            return;
        }
        match event {
            Event::Connected(peer) if !connected => {
                let _ = writeln!(io::stderr(), "Connecting to {}:{}", peer.ip(), peer.port());
                connected = true;
            }
            Event::Redirect(next) => {
                let _ = writeln!(
                    io::stderr(),
                    "Redirected to {} on {}",
                    display(next.target()),
                    next.host()
                );
            }
            Event::Encrypted if options.verbose => {
                let _ = writeln!(io::stderr(), "TLS handshake complete");
            }
            _ => (),
        }
    })?)
}

fn copy(response: &mut Response, sink: &mut Sink, expected: Option<u64>) -> Result<u64, Failure> {
    let mut bytes = 0u64;
    loop {
        let data = match response.fill_buf() {
            Ok([]) => break,
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Err(Failure::Short),
            Err(e) => return Err(Error::from(e).into()),
        };
        let count = data.len();
        bytes = bytes.checked_add(count as u64).ok_or(Failure::Short)?;
        if expected.is_some_and(|size| bytes > size) {
            return Err(Failure::Resume);
        }
        sink.write_all(data).map_err(Failure::Write)?;
        response.consume(count);
    }
    if expected.is_some_and(|size| bytes != size) {
        return Err(Failure::Short);
    }
    sink.flush().map_err(Failure::Write)?;
    Ok(bytes)
}

fn download(options: &mut Options<'_>, url: Url, shared: &mut Option<Sink>) -> Result<(), Failure> {
    let mut existing = Existing::inspect(options, &url)?;
    let retry = (options.resume && options.method()? == Method::Get).then(|| url.clone());
    let mut response = send(options, url, existing.as_ref().and_then(Existing::range))?;
    if response.status() == 204
        && let Some(url) = retry
    {
        // This is the only resume retry. Never repeat an upload.
        drop(response);
        // A 204 retries as a *normal* request: the implicit basename is
        // exclusive again. An explicit -O still authorizes replacement.
        if options.output.is_none() {
            existing = None;
        }
        response = send(options, url, None)?;
    }
    let (offset, expected) = match (response.status(), response.resume_from) {
        (200 | 204, _) => (0, None),
        (206 | 416, None) => return Err(Failure::Resume),
        (206, Some(start)) => {
            let start = start.get();
            let len = output::remaining(output::content_range(&response)?, start)
                .ok_or(Failure::Resume)?;
            if response.content_length().is_some_and(|n| n != len) {
                return Err(Failure::Resume);
            }
            (start, Some(len))
        }
        (416, Some(start)) => {
            let content = output::content_range(&response)?;
            if !existing
                .as_ref()
                .is_some_and(|old| old.complete(options, response.url(), start, content))
            {
                return Err(Failure::Resume);
            }
            if !options.quiet {
                let _ = writeln!(
                    io::stderr(),
                    "File download already fully retrieved; nothing to do."
                );
            }
            return Ok(());
        }
        (status, _) => return Err(Failure::Http(status)),
    };

    let show = !options.quiet && !options.spider;
    if show {
        let name = output::filename(options, response.url()).to_string_lossy();
        let name = display(&name);
        if options.output.is_some_and(|o| o == "-") {
            let _ = writeln!(io::stderr(), "Writing to stdout");
        } else if shared.is_none() {
            let _ = writeln!(io::stderr(), "Writing to '{name}'");
        }
        response.observe(progress::meter(
            name.into(),
            offset,
            expected.or(response.content_length()),
        ));
    }
    let mut local = None;
    let slot = if options.output.is_some() {
        shared
    } else {
        &mut local
    };
    let sink = match slot {
        Some(sink) => sink,
        None => slot.insert(output::open(
            options,
            &response,
            existing.as_ref(),
            offset > 0,
        )?),
    };
    let expected = if response.sent_method == Method::Head {
        None
    } else {
        expected
    };
    let result = copy(&mut response, sink, expected);
    if show {
        if result.is_ok() {
            response.finish_progress();
        }
        let _ = writeln!(io::stderr());
    }
    let bytes = result?.saturating_add(offset);
    if !options.quiet {
        let _ = writeln!(io::stderr(), "Download completed ({bytes} bytes)");
    }
    Ok(())
}

/// Run a Linux invocation, including argv[0]. Returns the uclient-fetch
/// exit code. The startup adapter owns argv masking and SIGPIPE handling.
pub fn run(args: Vec<Vec<u8>>) -> i32 {
    let Some(mut options) = options::parse(&args) else {
        return 1;
    };
    let mut shared = None;
    let mut status = 0;
    let urls = std::mem::take(&mut options.urls);
    if options.resume && urls.len() > 1 && options.output.is_some_and(|o| o != "-") {
        if !options.quiet {
            let _ = Failure::Resume.print();
        }
        return 8;
    }
    for (index, raw) in urls.into_iter().enumerate() {
        let target = std::str::from_utf8(raw)
            .map_err(|_| Error::Url)
            .and_then(Url::parse);
        let result = match target {
            Ok(url) => {
                if index == 0 && !options.quiet {
                    let _ = writeln!(
                        io::stderr(),
                        "Downloading '{}{}{}'",
                        url.scheme().prefix(),
                        url.authority(false),
                        display(url.target())
                    );
                }
                download(&mut options, url, &mut shared)
            }
            Err(error) => Err(error.into()),
        };
        if let Err(failure) = result {
            // As in C, the reason survives -q: apk and scripts run quietly,
            // and a wrong clock is otherwise indistinguishable from an attack.
            if let Failure::Request(Error::Certificate(distrust)) = &failure
                && let Some(reason) = distrust.reason()
            {
                let _ = writeln!(io::stderr(), "SSL verify error: {reason}");
            }
            if !options.quiet {
                let _ = failure.print();
            }
            if status == 0 {
                status = failure.status();
            }
            if matches!(failure, Failure::Write(_)) {
                break;
            }
        }
    }
    status
}
