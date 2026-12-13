//! Native cgi-io applets. The HTTP server still executes a separate CGI;
//! no request, descriptors, privilege or session decisions cross invocations.

mod form;
mod multipart;
mod upload;

use owrt_ubus::{blob, Connection, MsgType};
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Entry {
    Upload,
    Download,
    Backup,
    Exec,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Grant<'a> {
    Entry(Entry),
    Read(&'a [u8]),
    Write(&'a [u8]),
    Exec(&'a [u8]),
}

impl Grant<'_> {
    fn query(&self, sid: &[u8]) -> owrt_ubus::BlobBuf {
        use Entry::*;
        let (scope, object, operation): (_, &[u8], _) = match self {
            Self::Entry(Upload) => ("cgi-io", b"upload", "write"),
            Self::Entry(Download) => ("cgi-io", b"download", "read"),
            Self::Entry(Backup) => ("cgi-io", b"backup", "read"),
            Self::Entry(Exec) => ("cgi-io", b"exec", "read"),
            Self::Read(path) => ("file", path, "read"),
            Self::Write(path) => ("file", path, "write"),
            Self::Exec(command) => ("file", command, "exec"),
        };
        super::bridge::access_query(sid, Some(scope), object, operation)
    }
}

type Access<'a> = dyn FnMut(&[u8], Grant<'_>) -> bool + 'a;

// A stable handle for re-opening a checked object, or discovering the
// resolved grant name without walking the path again. The caller must
// keep the descriptor alive until the operation completes.
fn proc_fd(fd: impl AsFd) -> String {
    format!("/proc/self/fd/{}", fd.as_fd().as_raw_fd())
}

// main.c:session_access uses a 500 ms invoke timeout. Bound connection
// and lookup as well. A request can reuse the connection, never a grant.
const ACCESS_MS: i32 = 500;

fn positive(fields: &[u8]) -> bool {
    // rpcd's session.access returns exactly one BOOL. A malformed tail,
    // a duplicate or a numerically truthy field of another type is not it.
    let Some((attr, end)) = blob::attr_at(fields, 0) else {
        return false;
    };
    end == fields.len()
        && matches!(attr.field(), Some(f)
        if f.name == "access" && attr.payload.get(2 + f.name.len()) == Some(&0)
            && f.ty == MsgType::Int8 as u32 && f.data == [1])
}

fn session_access(bus: &mut Option<Connection>, sid: &[u8], grant: Grant<'_>) -> bool {
    if bus.is_none() {
        *bus = Connection::connect_timeout(None, Duration::from_millis(ACCESS_MS as u64)).ok();
    }
    let Some(conn) = bus else { return false };
    let allowed = conn.lookup_id("session", ACCESS_MS).and_then(|id| {
        let request = grant.query(sid);
        conn.invoke(id, "access", request.payload(), ACCESS_MS)
    });
    let granted = allowed.is_ok_and(|reply| positive(&reply.fields_view()));
    // A transfer can run for the whole script timeout. Do not retain
    // the bus socket or its RX buffers while streaming or across exec.
    // Only the entry check can have a guaranteed follow-up. A failed
    // full-command check will reconnect for the executable ACL, like C.
    if !granted
        || !matches!(
            grant,
            Grant::Entry(Entry::Upload | Entry::Download | Entry::Exec)
        )
    {
        *bus = None;
    }
    granted
}

// URL-encoded bodies already have one exactly sized buffer. Reading them
// directly avoids allocating another 8 KiB for Stdin's global BufReader.
// This process uses only one of the two stdin paths, never both.
struct FormInput;

impl Read for FormInput {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        Ok(rustix::io::read(rustix::stdio::stdin(), buf)?)
    }
}

/// Return None only for normal httpd invocations. In particular, invoking
/// the private multiplexer directly must not accidentally start a daemon.
pub(super) fn dispatch() -> Option<i32> {
    let arg = std::env::args_os().next()?;
    let entry = match Path::new(&arg).file_name()?.as_bytes() {
        b"cgi-upload" => Entry::Upload,
        b"cgi-download" => Entry::Download,
        b"cgi-backup" => Entry::Backup,
        b"cgi-exec" => Entry::Exec,
        b"cgi-io" => return Some(255),
        _ => return None,
    };
    let content_type = std::env::var("CONTENT_TYPE").unwrap_or_default();
    let length = std::env::var("CONTENT_LENGTH");
    let length = match length.as_deref() {
        Err(std::env::VarError::NotPresent) => None,
        Ok(text) => Some(text.parse::<u64>().unwrap_or(0)),
        _ => Some(0),
    };
    let mut bus = None;
    let access = &mut |sid: &[u8], grant: Grant<'_>| session_access(&mut bus, sid, grant);
    let mut output = io::stdout().lock();
    if entry == Entry::Upload {
        // Drain even on early rejection, as the original does. No request
        // bytes are accumulated while the relay finishes feeding the pipe.
        let mut body = io::stdin().lock().take(length.unwrap_or(u64::MAX));
        let result = upload::receive(&mut body, &content_type, access);
        drop(bus); // Also close on incomplete metadata before the file grant.
        let drained =
            io::copy(&mut body, &mut io::sink()).is_ok() && (length.is_none() || body.limit() == 0);
        Some(upload::reply(&mut output, result, drained))
    } else {
        Some(form::run(
            entry,
            &content_type,
            length,
            &mut FormInput,
            &mut output,
            access,
        ))
    }
}
