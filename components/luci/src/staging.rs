//! Fixed upload slots, session receipts and one-use review. Only approved
//! paths are ever published. An external writer is not bound by our locks.
use crate::{
    bus::{Call, object, string},
    cgi::{Response, Status, edit_lock},
    session::{Session, fresh_token, valid_id},
};
use owrt_ubus::digest::Md5;
use owrt_ubus::json::Json;
use rustix::fs::{self, AtFlags, Mode, OFlags};
use sha2::{Digest, Sha256};
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Backup,
    Image,
    Apk,
    Ipk,
}

pub(crate) struct Receipt {
    pub len: usize,
    pub md5: String,
    pub sha: String,
}

pub(crate) struct Claim {
    slot: Slot,
    id: String,
    pub receipt: Receipt,
    _edit: File,
    _package: Option<File>,
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn digest(input: impl Read, mut target: impl Write, len: usize) -> io::Result<Receipt> {
    let mut md5 = Md5::new();
    let mut sha = Sha256::new();
    let mut buf = [0_u8; 16384];
    let mut src = input.take(len as u64);
    while src.limit() > 0 {
        let n = src.read(&mut buf)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        target.write_all(&buf[..n])?;
        md5.update(&buf[..n]);
        sha.update(&buf[..n]);
    }
    let md5 = hex(&md5.finish());
    Ok(Receipt {
        len,
        md5,
        sha: hex(&sha.finalize()),
    })
}

fn identity(meta: &Metadata) -> Result<String, Status> {
    if !meta.is_file() || meta.uid() != 0 || meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
        return Err(Status::Bad);
    }
    Ok(format!(
        "{}:{}:{}:{}:{}:{}:{}",
        meta.dev(),
        meta.ino(),
        meta.size(),
        meta.ctime(),
        meta.ctime_nsec(),
        meta.mtime(),
        meta.mtime_nsec()
    ))
}

fn reopen(path: &str) -> Result<File, Status> {
    fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map(File::from)
    .map_err(|_| Status::Bad)
}
fn inspect(file: File) -> Result<Receipt, Status> {
    let size = file.metadata().map_err(|_| Status::Bad)?.len();
    let len = usize::try_from(size).map_err(|_| Status::TooLarge)?;
    digest(&file, io::sink(), len).map_err(|_| Status::Unavailable)
}
impl Slot {
    pub(crate) fn uploaded(self, sha: &str) -> bool {
        let Ok(file) = reopen(self.path()) else {
            return false;
        };
        let Ok(meta) = file.metadata() else {
            return false;
        };
        let Ok(id) = identity(&meta) else {
            return false;
        };
        inspect(file).is_ok_and(|data| data.sha == sha) && self.current().is_ok_and(|now| now == id)
    }
    fn package_lock(self) -> Result<Option<File>, Status> {
        match self {
            Self::Backup | Self::Image => Ok(None),
            Self::Apk | Self::Ipk => crate::packages::upload_lock()
                .map(Some)
                .map_err(|_| Status::Unavailable),
        }
    }
    fn slot(self) -> &'static str {
        match self {
            Self::Backup => "luci-rs-backup",
            Self::Image => "luci-rs-image",
            Self::Apk | Self::Ipk => "luci-rs-package",
        }
    }
    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::Backup => "/tmp/backup.tar.gz",
            Self::Image => "/tmp/firmware.bin",
            Self::Apk => "/tmp/upload.apk",
            Self::Ipk => "/tmp/upload.ipk",
        }
    }
    pub(crate) fn authorize(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        if !s.has(bus, "cgi-io", "upload", "write") {
            return Err(Status::Forbidden);
        }
        if !s.has(bus, "file", self.path(), "write") || !s.permits(bus, "file", "remove") {
            return Err(Status::Forbidden);
        }
        Ok(())
    }
    fn current(self) -> Result<String, Status> {
        identity(&std::fs::symlink_metadata(self.path()).map_err(|_| Status::Bad)?)
    }
    pub(crate) fn remove(self, bus: &mut impl Call, s: &Session, id: &str) -> Result<(), Status> {
        if self.current()? != id {
            return Err(Status::Bad);
        }
        s.invoke(bus, "file", "remove", [("path", string(self.path()))])
            .map_err(Status::Ubus)?;
        Ok(())
    }
    fn ticket(self, bus: &mut impl Call, s: &Session) -> Result<String, Status> {
        let value = bus
            .call(
                "session",
                "get",
                object([
                    ("ubus_rpc_session", string(&s.id)),
                    ("keys", Json::Array(vec![string(self.slot())])),
                ]),
            )
            .map_err(Status::Ubus)?;
        value
            .get("values")
            .and_then(|x| x.get(self.slot()))
            .and_then(Json::as_str)
            .map(str::to_owned)
            .ok_or(Status::Bad)
    }
    fn remember(self, bus: &mut impl Call, s: &Session, value: &str) -> Result<(), Status> {
        bus.call(
            "session",
            "set",
            object([
                ("ubus_rpc_session", string(&s.id)),
                ("values", object([(self.slot(), string(value))])),
            ]),
        )
        .map_err(Status::Ubus)?;
        if self.ticket(bus, s)? != value {
            return Err(Status::Unavailable);
        }
        Ok(())
    }

    pub(crate) fn issue(
        self,
        bus: &mut impl Call,
        s: &Session,
        receipt: &Receipt,
        id: &str,
    ) -> Result<String, Status> {
        if self.current()? != id {
            return Err(Status::Bad);
        }
        let key = fresh_token().map_err(Status::Ubus)?;
        self.remember(bus, s, &format!("{key}:{}:{id}", receipt.sha))?;
        Ok(key)
    }
    pub(crate) fn receive<B: Call>(
        self,
        bus: &mut B,
        s: &Session,
        len: usize,
        expected: Option<[u8; 64]>,
        inspect: impl FnOnce(&mut B, &Receipt, &str) -> Result<Response, Status>,
    ) -> Result<Response, Status> {
        self.authorize(bus, s)?;
        let stats = fs::statvfs("/tmp").map_err(|_| Status::Unavailable)?;
        if len as u64 > stats.f_bavail.saturating_mul(stats.f_frsize) {
            return Err(Status::TooLarge);
        }
        // Anonymous until complete: abrupt CGI death cannot leave a
        // partial upload reachable at the well-known name.
        let file = File::from(
            fs::open(
                "/tmp",
                OFlags::TMPFILE | OFlags::RDWR | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|_| Status::Unavailable)?,
        );
        let receipt = digest(io::stdin().lock(), &file, len).map_err(|e| {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                Status::Bad
            } else {
                Status::Unavailable
            }
        })?;
        // An ASU response supplies a checksum, not authority to install.
        // Mismatch must never replace a previously reviewed file.
        if expected.is_some_and(|sha| !sha.eq_ignore_ascii_case(receipt.sha.as_bytes())) {
            return Ok(Response::json(
                object([("state", string("checksum"))]).to_bytes(),
            ));
        }
        file.sync_data().map_err(|_| Status::Unavailable)?;
        let _guard = edit_lock()?;
        let _package = self.package_lock()?;
        self.authorize(bus, s)?;
        let name = format!("/tmp/.luci-{}", fresh_token().map_err(Status::Ubus)?);
        let from = format!("/proc/self/fd/{}", file.as_raw_fd());
        fs::linkat(
            fs::CWD,
            from.as_str(),
            fs::CWD,
            name.as_str(),
            AtFlags::SYMLINK_FOLLOW,
        )
        .map_err(|_| Status::Unavailable)?;
        if std::fs::rename(&name, self.path()).is_err() {
            let _ = std::fs::remove_file(&name);
            return Err(Status::Unavailable);
        }
        let id = identity(&file.metadata().map_err(|_| Status::Unavailable)?)?;
        if self.current()? != id {
            return Err(Status::Bad);
        }

        let checked = inspect(bus, &receipt, &id);
        if checked.is_err() {
            let _ = self.remove(bus, s, &id);
        }
        checked
    }

    pub(crate) fn claim(
        self,
        bus: &mut impl Call,
        s: &Session,
        key: &str,
        cleanup: bool,
    ) -> Result<Claim, Status> {
        if !valid_id(key) {
            return Err(Status::Bad);
        }
        let edit = edit_lock()?;
        let package = self.package_lock()?;
        self.authorize(bus, s)?;
        let id = self.current()?;
        let marker = self.ticket(bus, s)?;
        let active = if cleanup {
            marker.strip_prefix('!').unwrap_or(&marker)
        } else {
            &marker
        };
        let mut parts = active.splitn(3, ':');
        let (Some(nonce), Some(sha), Some(saved)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(Status::Bad);
        };
        if key != nonce || saved != id {
            return Err(Status::Bad);
        }
        let file = reopen(self.path())?;
        if identity(&file.metadata().map_err(|_| Status::Bad)?)? != id {
            return Err(Status::Bad);
        }
        let receipt = inspect(file)?;
        if receipt.sha != sha {
            return Err(Status::Bad);
        }
        Ok(Claim {
            slot: self,
            id,
            receipt,
            _edit: edit,
            _package: package,
        })
    }
}
impl Claim {
    pub(crate) fn consume(&self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        // Consume before the first irreversible call, even if its reply
        // is lost. No automatic retries of reset, flash, restore or reboot.
        bus.call(
            "session",
            "unset",
            object([
                ("ubus_rpc_session", string(&s.id)),
                ("keys", Json::Array(vec![string(self.slot.slot())])),
            ]),
        )
        .map_err(Status::Ubus)?;
        if self.slot.current()? != self.id {
            return Err(Status::Bad);
        }

        Ok(())
    }
    pub(crate) fn remove(&self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        self.slot.remove(bus, s, &self.id)
    }
    pub(crate) fn cleanup_only(
        &self,
        bus: &mut impl Call,
        s: &Session,
        key: &str,
    ) -> Result<(), Status> {
        self.slot
            .remember(bus, s, &format!("!{key}:{}:{}", self.receipt.sha, self.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn digest_streams_binary_content_and_stops_at_content_length() {
        let mut input = &b"abc-next-request"[..];
        let mut sink = Vec::new();
        let v = digest(&mut input, &mut sink, 3).unwrap();
        assert_eq!(input, b"-next-request");
        assert_eq!(sink, b"abc");
        assert_eq!(v.md5, "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            v.sha,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let bytes = (0..33333).map(|i| (i % 256) as u8).collect::<Vec<_>>();
        let mut result = Vec::new();
        let file = digest(bytes.as_slice(), &mut result, bytes.len()).unwrap();
        assert_eq!(bytes, result);
        assert_eq!(file.sha, hex(&Sha256::digest(&bytes)));
        assert!(digest(bytes.as_slice(), io::sink(), bytes.len() + 1).is_err());
    }
}
