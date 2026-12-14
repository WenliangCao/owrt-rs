//! Upload lifecycle: authorize -> anonymous staging -> complete framing
//! and checksums -> atomic publication. No path is reopened for hashing.

use super::multipart::{Part, Parts};
use super::{proc_fd, Access, Entry, Grant};
use owrt_ubus::digest::Md5;
use owrt_ubus::file_acl::canonicalize_bytes;
use ring::digest::{Context, Digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use rustix::fs::{self, AtFlags, Mode, OFlags};
use rustix::io::Errno;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, Seek, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub(super) struct Failure(&'static str, i32);

const INVALID: Failure = Failure("Invalid request", 22);
const NO_DATA: Failure = Failure("No file data received", 22);
const PUBLISH: &str = "Failed to open target file";
const WRITE: &str = "I/O failure while writing target file";
const MODE: &str = "Failed to chmod target file";

impl Failure {
    fn io(message: &'static str, error: impl Into<io::Error>) -> Self {
        Self(message, error.into().raw_os_error().unwrap_or(5))
    }
}

pub(super) struct Upload {
    dir: OwnedFd,
    leaf: OsString,
    mode: Mode,
    temp: File,
    receipt: Receipt,
}

struct Receipt {
    len: u64,
    md5: [u8; 16],
    sha256: Digest,
}

fn scalar(input: &mut Parts<'_, impl BufRead>) -> Result<Vec<u8>, Failure> {
    let mut value = Vec::new();
    input
        .body(|chunk| {
            // PATH_MAX for path-like metadata. Session IDs and octal modes
            // normally need just 32 and 3 bytes respectively.
            if value.len() + chunk.len() >= 4096 || chunk.contains(&0) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            value.extend_from_slice(chunk);
            Ok(())
        })
        .map_err(|_| INVALID)?;
    Ok(value)
}

fn permission(raw: &[u8]) -> Result<Mode, Failure> {
    if raw.is_empty() || raw.len() > 4 || raw.iter().any(|b| !(b'0'..=b'7').contains(b)) {
        return Err(INVALID);
    }
    let bits = raw
        .iter()
        .fold(0u32, |n, &b| (n << 3) | u32::from(b - b'0'));
    if bits > 0o777 {
        return Err(INVALID);
    }
    Ok(Mode::from_raw_mode(bits))
}

// Like rpcd remove, replacement follows the parent but not the final
// link. Pin the authorized directory *before* accepting the file bytes.
fn destination(
    name: &[u8],
    sid: &[u8],
    check: &mut Access<'_>,
) -> Result<(OwnedFd, OsString), Failure> {
    let path = Path::new(OsStr::from_bytes(name));
    let leaf = path.file_name().ok_or(Failure(PUBLISH, 22))?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = fs::open(
        parent,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| Failure::io(PUBLISH, e))?;
    let resolved = std::fs::read_link(proc_fd(&dir)).map_err(|e| Failure::io(PUBLISH, e))?;
    if resolved != parent
        && !check(
            sid,
            Grant::Write(resolved.join(leaf).as_os_str().as_bytes()),
        )
    {
        return Err(Failure("Access to path denied by ACL", 1));
    }
    Ok((dir, leaf.to_owned()))
}

pub(super) fn receive(
    input: &mut impl BufRead,
    content_type: &str,
    check: &mut Access<'_>,
) -> Result<Upload, Failure> {
    let mut parts = Parts::start(input, content_type).map_err(|_| INVALID)?;
    let mut sid = None;
    let mut path = None;
    let mut mode = Mode::RUSR | Mode::WUSR;
    while let Some(part) = parts.header().map_err(|_| INVALID)? {
        match part {
            Part::Session => {
                let session = scalar(&mut parts)?;
                if sid.is_some() || !check(&session, Grant::Entry(Entry::Upload)) {
                    return Err(Failure("Upload permission denied", 1));
                }
                sid = Some(session);
            }
            Part::Filename => path = canonicalize_bytes(&scalar(&mut parts)?),
            Part::Mode => mode = permission(&scalar(&mut parts)?)?,
            Part::Unknown => parts.body(|_| Ok(())).map_err(|_| INVALID)?,
            Part::Data => {
                let sid = sid.ok_or(Failure("File data without session", 22))?;
                let path = path.ok_or(Failure("File data without name", 22))?;
                if !check(&sid, Grant::Write(&path)) {
                    return Err(Failure("Access to path denied by ACL", 1));
                }
                let (dir, leaf) = destination(&path, &sid, check)?;
                let temp = fs::open(
                    "/tmp",
                    OFlags::TMPFILE | OFlags::RDWR | OFlags::CLOEXEC,
                    Mode::RUSR | Mode::WUSR,
                )
                .map_err(|e| Failure::io("Failed to create temporary file", e))?;
                let mut temp = File::from(temp);
                let mut md5 = Md5::new();
                let mut sha256 = Context::new(&SHA256);
                let mut len = 0u64;
                parts
                    .body(|chunk| {
                        temp.write_all(chunk)?;
                        md5.update(chunk);
                        sha256.update(chunk);
                        len += chunk.len() as u64;
                        Ok(())
                    })
                    .map_err(|e| {
                        if e.kind() == io::ErrorKind::InvalidData {
                            INVALID
                        } else {
                            Failure::io("I/O failure while writing temporary file", e)
                        }
                    })?;
                if len == 0 {
                    return Err(NO_DATA);
                }
                // The first file is the only transaction. As in main.c,
                // later parts cannot change its authorized path or mode.
                while parts.header().map_err(|_| INVALID)?.is_some() {
                    parts.body(|_| Ok(())).map_err(|_| INVALID)?;
                }
                return Ok(Upload {
                    dir,
                    leaf,
                    mode,
                    temp,
                    receipt: Receipt {
                        len,
                        md5: md5.finish(),
                        sha256: sha256.finish(),
                    },
                });
            }
        }
    }
    Err(NO_DATA)
}

/// Only own a named file after EXCL creation or successful link. Cleanup
/// never unlinks the requested path, even if a later operation fails.
struct Stage<'a> {
    dir: &'a OwnedFd,
    name: String,
    armed: bool,
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::unlinkat(self.dir, self.name.as_str(), AtFlags::empty());
        }
    }
}

impl Upload {
    fn publish(mut self) -> Result<Receipt, Failure> {
        let dir = self.dir;
        let leaf = self.leaf.as_os_str();
        let mut nonce = [0; 16];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| Failure(PUBLISH, 5))?;
        let name = format!(".cgi-io-{:032x}", u128::from_ne_bytes(nonce));
        let mut stage = Stage {
            dir: &dir,
            name,
            armed: false,
        };
        let source = proc_fd(&self.temp);
        let target = match fs::linkat(
            fs::CWD,
            source.as_str(),
            &dir,
            stage.name.as_str(),
            AtFlags::SYMLINK_FOLLOW,
        ) {
            Ok(()) => {
                stage.armed = true;
                self.temp
            }
            Err(Errno::EXIST) => return Err(Failure(PUBLISH, 17)),
            Err(_) => {
                // A different mount (e.g. overlay vs tmpfs) cannot hardlink
                // the anonymous inode. Copy once, privately, never to the
                // old name. No second hash traversal is needed.
                self.temp
                    .rewind()
                    .map_err(|e| Failure::io("Failed to rewind temp file", e))?;
                let fd = fs::openat(
                    &dir,
                    stage.name.as_str(),
                    OFlags::CREATE
                        | OFlags::EXCL
                        | OFlags::WRONLY
                        | OFlags::CLOEXEC
                        | OFlags::NOFOLLOW,
                    Mode::RUSR | Mode::WUSR,
                )
                .map_err(|e| Failure::io(PUBLISH, e))?;
                stage.armed = true;
                let mut target = File::from(fd);
                if io::copy(&mut self.temp, &mut target).map_err(|e| Failure::io(WRITE, e))?
                    != self.receipt.len
                {
                    return Err(Failure(WRITE, 5));
                }
                target.sync_data().map_err(|e| Failure::io(WRITE, e))?;
                target
            }
        };
        let expected = target.metadata().map_err(|e| Failure::io(WRITE, e))?;
        if expected.len() != self.receipt.len {
            return Err(Failure(WRITE, 5));
        }
        fs::fchmod(&target, self.mode).map_err(|e| Failure::io(MODE, e))?;
        fs::renameat(&dir, stage.name.as_str(), &dir, leaf).map_err(|e| Failure::io(PUBLISH, e))?;
        stage.armed = false;
        // A simultaneous replacement must not receive our digest. The
        // held fd prevents inode reuse across the identity check.
        let actual = fs::statat(&dir, leaf, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|e| Failure::io(PUBLISH, e))?;
        if actual.st_ino != expected.ino()
            || actual.st_dev != expected.dev()
            || actual.st_size != expected.len() as i64
            || i128::from(actual.st_mtime) != i128::from(expected.mtime())
            || i128::from(actual.st_mtime_nsec) != i128::from(expected.mtime_nsec())
        {
            return Err(Failure(WRITE, 5));
        }
        Ok(self.receipt)
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

pub(super) fn reply(
    output: &mut impl Write,
    upload: Result<Upload, Failure>,
    drained: bool,
) -> i32 {
    let result = upload.and_then(|upload| {
        if drained {
            upload.publish()
        } else {
            Err(INVALID)
        }
    });
    let head = "Status: 200 OK\r\nContent-Type: text/plain\r\n\r\n";
    let (body, status) = match result {
        Ok(r) => (
            format!(
                "{head}{{\n\t\"size\": {},\n\t\"checksum\": \"{}\",\n\t\"sha256sum\": \"{}\"\n}}\n",
                r.len,
                hex(&r.md5),
                hex(r.sha256.as_ref())
            ),
            0,
        ),
        Err(Failure(message, code)) => (
            format!(
                "{head}{{\n\t\"message\": \"{message}\",\n\t\"failure\": [ {code}, \"{}\" ]\n}}\n",
                owrt_platform::unix::error_text(code)
            ),
            if message == INVALID.0 { 255 } else { 0 },
        ),
    };
    if output
        .write_all(body.as_bytes())
        .and_then(|_| output.flush())
        .is_ok()
    {
        status
    } else {
        255
    }
}
