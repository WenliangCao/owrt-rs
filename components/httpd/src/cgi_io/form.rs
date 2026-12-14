//! URL-encoded download, backup and exec. Resolve and authorize a plan
//! before writing a successful status or transferring control.

use super::{proc_fd, Access, Entry, Grant};
use owrt_platform::httpd::{localtime, replace_cgi};
use owrt_ubus::file_acl::{canonicalize_bytes, exec_lookup_os};
use rustix::io::Errno;
use std::ffi::{CString, OsStr};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};

// util.h: POST_LIMIT is exclusive; filedata is *not* subject to this limit.
const POST_LIMIT: u64 = 131_072;
const FORM: &str = "application/x-www-form-urlencoded";

#[derive(Debug)]
struct Failure(u16, &'static str, Option<i32>);
const BAD_FORM: Failure = Failure(400, "Invalid form data", None);
const BAD_COMMAND: Failure = Failure(400, "Invalid command parameter", None);
const NOT_FOUND: Failure = Failure(404, "Executable not found", None);

impl Failure {
    fn respond(&self, out: &mut impl Write) -> io::Result<()> {
        let Self(code, message, errno) = *self;
        let detail = errno
            .map(|v| format!(": {}", owrt_platform::unix::error_text(v)))
            .unwrap_or_default();
        write!(
            out,
            "Status: {code} {message}\r\nContent-Type: text/plain\r\n\r\n{message}{detail}\n"
        )
    }
}

#[derive(Default)]
struct Fields<'a> {
    sid: Option<&'a [u8]>,
    object: Option<&'a [u8]>,
    filename: Option<&'a [u8]>,
    mime: Option<&'a [u8]>,
    stderr: bool,
}

fn nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

// Decode in place. Unlike HTTP path decoding, '+' means space and
// values need not be UTF-8 (LuCI's latin1 exec_direct option).
fn decode(bytes: &mut [u8]) -> Option<&[u8]> {
    let (mut read, mut write) = (0, 0);
    while read < bytes.len() {
        let byte = match bytes[read] {
            b'+' => b' ',
            b'%' => {
                let hi = nibble(*bytes.get(read + 1)?)?;
                let lo = nibble(*bytes.get(read + 2)?)?;
                read += 2;
                hi * 16 + lo
            }
            byte => byte,
        };
        if byte == 0 {
            return None;
        }
        bytes[write] = byte;
        write += 1;
        read += 1;
    }
    Some(&bytes[..write])
}

fn parse(entry: Entry, body: &mut [u8]) -> Option<Fields<'_>> {
    let mut fields = Fields::default();
    let mut remaining = match entry {
        Entry::Backup => 1,
        Entry::Download => 4,
        Entry::Exec => 5,
        Entry::Upload => return None,
    };
    for part in body.split_mut(|&b| b == b'&') {
        let Some(eq) = part.iter().position(|&b| b == b'=') else {
            continue;
        };
        let (key, value) = part.split_at_mut(eq);
        let value = &mut value[1..];
        match (&*key, entry) {
            (b"sessionid", _) => fields.sid = Some(decode(value)?),
            (b"path", Entry::Download) | (b"command", Entry::Exec) => {
                fields.object = Some(decode(value)?)
            }
            (b"filename", Entry::Download | Entry::Exec) => fields.filename = Some(decode(value)?),
            (b"mimetype", Entry::Download | Entry::Exec) => fields.mime = Some(decode(value)?),
            (b"stderr", Entry::Exec) => fields.stderr = decode(value)? == b"1",
            _ => continue,
        }
        remaining -= 1;
        if remaining == 0 {
            break;
        }
    }
    Some(fields)
}

fn header(value: &[u8], allowed: &[u8], error: &'static str) -> Result<String, Failure> {
    if !value
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || allowed.contains(b))
    {
        return Err(Failure(400, error, None));
    }
    String::from_utf8(value.to_owned()).map_err(|_| Failure(400, error, None))
}

struct Headers {
    mime: String,
    filename: Option<String>,
}

impl Headers {
    fn checked(fields: &Fields<'_>) -> Result<Self, Failure> {
        let filename = fields
            .filename
            .map(|v| header(v, b" ()<>@,;:[]?.=%-", "Invalid characters in filename"))
            .transpose()?;
        let mime = header(
            fields.mime.unwrap_or(b"application/octet-stream"),
            b" .;=/-",
            "Invalid characters in mimetype",
        )?;
        Ok(Self { mime, filename })
    }

    fn send(&self, output: &mut impl Write, length: u64) -> io::Result<()> {
        write!(output, "Status: 200 OK\r\nContent-Type: {}\r\n", self.mime)?;
        if let Some(name) = &self.filename {
            write!(
                output,
                "Content-Disposition: attachment; filename=\"{name}\"\r\n"
            )?;
        }
        if length > 0 {
            write!(output, "Content-Length: {length}\r\n")?;
        }
        output.write_all(b"\r\n")?;
        output.flush()
    }

    fn backup() -> Self {
        let uname = rustix::system::uname();
        let host = uname
            .nodename()
            .to_str()
            .ok()
            .filter(|s| {
                s.len() < 63
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
            })
            .unwrap_or("OpenWrt");
        let date = localtime(None)
            .map(|t| format!("{:04}-{:02}-{:02}", t.year + 1900, t.mon + 1, t.mday))
            .unwrap_or_default();
        Self {
            mime: "application/x-targz".to_owned(),
            filename: Some(format!("backup-{host}-{date}.tar.gz")),
        }
    }
}

struct Download {
    file: File,
    size: u64,
    headers: Headers,
}

impl Download {
    fn open(fields: &Fields<'_>, sid: &[u8], check: &mut Access<'_>) -> Result<Self, Failure> {
        let path = fields
            .object
            .and_then(canonicalize_bytes)
            .filter(|p| check(sid, Grant::Read(p)))
            .ok_or(Failure(403, "Access to path denied by ACL", None))?;
        let path = OsStr::from_bytes(&path);
        let stat_error =
            |e: io::Error| Failure(404, "Failed to stat requested path", e.raw_os_error());
        // Inspect without opening a device for I/O. Reopen *that inode*
        // only after both the requested and any resolved names are granted.
        let node = OpenOptions::new()
            .read(true)
            .custom_flags(rustix::fs::OFlags::PATH.bits() as i32)
            .open(path)
            .map_err(stat_error)?;
        let metadata = node.metadata().map_err(stat_error)?;
        if !metadata.is_file() && !metadata.file_type().is_block_device() {
            return Err(Failure(
                403,
                "Requested path is not a regular file or block device",
                None,
            ));
        }
        let source = proc_fd(&node);
        let resolved = std::fs::read_link(&source).map_err(stat_error)?;
        if resolved.as_os_str() != path && !check(sid, Grant::Read(resolved.as_os_str().as_bytes()))
        {
            return Err(Failure(403, "Access to path denied by ACL", None));
        }
        let headers = Headers::checked(fields)?;
        let file = File::open(source)
            .map_err(|e| Failure(500, "Failed to open requested path", e.raw_os_error()))?;
        let size = if metadata.file_type().is_block_device() {
            owrt_platform::httpd::block_bytes(&file).unwrap_or(0)
        } else {
            metadata.len()
        };
        Ok(Self {
            file,
            size,
            headers,
        })
    }

    fn send(mut self, out: &mut (impl Write + AsFd)) -> io::Result<()> {
        self.headers.send(out, self.size)?;
        // /proc and other virtual files may report zero yet produce data.
        if self.size == 0 {
            io::copy(&mut self.file, out)?;
            return Ok(());
        }
        let mut left = self.size;
        while left > 0 {
            match rustix::fs::sendfile(&*out, &self.file, None, left as usize) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(sent) => left -= sent as u64,
                Err(Errno::INTR) => continue,
                Err(Errno::NOSYS | Errno::INVAL | Errno::OPNOTSUPP) => {
                    // sendfile advances the input offset. Never restart at
                    // byte zero or send more bytes than the declared length.
                    if io::copy(&mut self.file.take(left), out)? != left {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    break;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}

/// One compact NUL-separated argv, not shell syntax. Whitespace separates
/// tokens; a backslash quotes exactly the following byte. A final backslash is
/// literal. Reconstitute the ACL name before changing directories.
fn command(line: &[u8]) -> Option<Vec<u8>> {
    let mut argv = Vec::with_capacity(line.len() + 1);
    let mut input = line.iter().copied();
    while let Some(b) = input.next() {
        if b == b'\\' {
            argv.push(input.next().unwrap_or(b));
        } else if b.is_ascii_whitespace() || b == 11 {
            if argv.last().is_some_and(|&last| last != 0) {
                argv.push(0);
            }
        } else {
            argv.push(b);
        }
    }
    if argv.is_empty() {
        return None;
    }
    if argv.last() != Some(&0) {
        argv.push(0);
    }
    Some(argv)
}

enum Producer {
    Backup,
    Command {
        path: CString,
        argv: Vec<u8>,
        stderr: bool,
    },
}

struct Program {
    producer: Producer,
    headers: Headers,
}

impl Program {
    fn prepare(fields: &Fields<'_>, sid: &[u8], check: &mut Access<'_>) -> Result<Self, Failure> {
        let headers = Headers::checked(fields)?;
        let argv = fields.object.and_then(command).ok_or(BAD_COMMAND)?;
        let end = argv.iter().position(|&b| b == 0).ok_or(BAD_COMMAND)?;
        let mut name = canonicalize_bytes(&argv[..end]).ok_or(BAD_COMMAND)?;
        let canonical_len = name.len();
        name.extend(
            argv[end..argv.len() - 1]
                .iter()
                .map(|&b| if b == 0 { b' ' } else { b }),
        );
        let allowed = check(sid, Grant::Exec(&name));
        let path = exec_lookup_os(OsStr::from_bytes(&name[..canonical_len])).ok_or(NOT_FOUND)?;
        if !allowed && !check(sid, Grant::Exec(path.as_bytes())) {
            return Err(Failure(403, "Access to command denied by ACL", None));
        }
        // A relative regular file found under docroot is not the same
        // object after chdir("/"). Only execute unambiguous resolved names.
        if !std::path::Path::new(&path).is_absolute() {
            return Err(BAD_COMMAND);
        }
        let path = CString::new(path.into_vec()).map_err(|_| BAD_COMMAND)?;
        Ok(Self {
            producer: Producer::Command {
                path,
                argv,
                stderr: fields.stderr,
            },
            headers,
        })
    }

    fn backup() -> Self {
        Self {
            producer: Producer::Backup,
            headers: Headers::backup(),
        }
    }

    fn execute(self, output: &mut (impl Write + AsFd)) -> io::Result<()> {
        // Stay in the HTTP relay's disposable child and on its output
        // pipe. Its existing timeout/backpressure/kill+wait now cover the
        // actual producer, not an intermediate fork + splice process.
        let null = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/null")?;
        rustix::stdio::dup2_stdin(&null)?;
        if matches!(self.producer, Producer::Command { stderr: true, .. }) {
            rustix::stdio::dup2_stderr(&*output)?;
        } else {
            rustix::stdio::dup2_stderr(&null)?;
        }
        std::env::set_current_dir("/")?;
        self.headers.send(output, 0)?;
        let err = match &self.producer {
            Producer::Backup => replace_cgi(
                c"/sbin/sysupgrade",
                b"/sbin/sysupgrade\0--create-backup\0-\0",
            ),
            Producer::Command { path, argv, .. } => replace_cgi(path, argv),
        };
        // Upstream's outer response has already committed 200. Its exec
        // child writes the diagnostic to the body on execv failure (not
        // for backup). Never run a second command or implicitly retry.
        if matches!(self.producer, Producer::Command { .. }) {
            Failure(500, "Failed execv(...)", err.raw_os_error()).respond(output)?;
        }
        Err(err)
    }
}

enum Plan {
    File(Download),
    Process(Program),
}

fn prepare(
    entry: Entry,
    content_type: &str,
    length: Option<u64>,
    input: &mut impl Read,
    check: &mut Access<'_>,
) -> Result<Plan, Failure> {
    if !content_type
        .split(';')
        .next()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case(FORM))
    {
        return Err(BAD_FORM);
    }
    let size = length
        .filter(|n| (1..POST_LIMIT).contains(n))
        .ok_or(BAD_FORM)?;
    let mut body = vec![0; size as usize];
    input.read_exact(&mut body).map_err(|_| BAD_FORM)?;
    let fields = parse(entry, &mut body).ok_or(BAD_FORM)?;
    let sid = fields
        .sid
        .filter(|v| check(v, Grant::Entry(entry)))
        .ok_or(Failure(
            403,
            match entry {
                Entry::Download => "Download permission denied",
                Entry::Backup => "Backup permission denied",
                Entry::Exec => "Exec permission denied",
                Entry::Upload => return Err(BAD_FORM),
            },
            None,
        ))?;
    match entry {
        Entry::Download => Download::open(&fields, sid, check).map(Plan::File),
        Entry::Backup => Ok(Plan::Process(Program::backup())),
        Entry::Exec => Program::prepare(&fields, sid, check).map(Plan::Process),
        Entry::Upload => Err(BAD_FORM),
    }
}

pub(super) fn run(
    entry: Entry,
    content_type: &str,
    length: Option<u64>,
    input: &mut impl Read,
    output: &mut (impl Write + AsFd),
    check: &mut Access<'_>,
) -> i32 {
    let stream = match prepare(entry, content_type, length, input, check) {
        Ok(Plan::File(download)) => download.send(output),
        Ok(Plan::Process(producer)) => producer.execute(output),
        Err(failure) => {
            let _ = failure.respond(output);
            return 255;
        }
    };
    // Headers may have been sent: terminate the stream, never append an
    // error document to an in-progress download.
    if stream.is_ok() && output.flush().is_ok() {
        0
    } else {
        255
    }
}
