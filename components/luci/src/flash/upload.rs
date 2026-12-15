//! The browser never receives an RPC session id. Only the current owner's
//! one-use ticket can confirm or remove the inspected file. Other tools can
//! still replace a pathname; a ticket is not a system-wide transaction.
use super::{
    Call, Json, Layout, Output, Page, Response, Session, Status, UPGRADE, authorized, edit_lock,
    exec, failure, json, object, render, result, string,
};
use crate::session::{fresh_token, valid_id};
use owrt_ubus::digest::Md5;
use rustix::fs::{self, AtFlags, Mode, OFlags};
use sha2::{Digest, Sha256};
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Artifact {
    Backup,
    Image,
}
pub(super) enum Options {
    Restore,
    Flash {
        keep: bool,
        force: bool,
        skip: bool,
        pkgs: bool,
    },
}
pub(super) struct Receipt {
    pub len: usize,
    pub md5: String,
    pub sha: String,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Gate {
    Allowed,
    Force,
    Blocked,
}
pub(super) struct Verdict {
    pub valid: bool,
    pub fits: bool,
    pub keep: bool,
    pub skip: bool,
    pub gate: Gate,
    pub test: Output,
}
impl Verdict {
    fn from_reply(data: &Json, test: Output, layout: &Layout, size: u64) -> Result<Self, Status> {
        let flag = |name| match data.get(name) {
            Some(Json::Bool(v)) => Ok(*v),
            _ => Err(Status::Unavailable),
        };
        let valid = flag("valid")?;
        let keep = flag("allow_backup")?;
        let fits = layout.bytes == 0 || size <= layout.bytes;
        let gate = if valid && fits && test.code == 0 {
            Gate::Allowed
        } else if flag("forceable")? {
            Gate::Force
        } else {
            Gate::Blocked
        };
        Ok(Self {
            valid,
            fits,
            keep,
            skip: layout.reset,
            gate,
            test,
        })
    }
    fn inspect(bus: &mut impl Call, s: &Session, size: u64) -> Result<Self, Status> {
        let layout = Layout::read(bus, s)?;
        if !layout.platform {
            return Err(Status::Bad);
        }
        let path = Artifact::Image.path();
        let data = s
            .invoke(
                bus,
                "system",
                "validate_firmware_image",
                [("path", string(path))],
            )
            .map_err(Status::Ubus)?;
        let test = exec(bus, s, UPGRADE, &["--test", path])?;
        Self::from_reply(&data, test, &layout, size)
    }
    fn args(
        &self,
        keep: bool,
        force: bool,
        skip: bool,
        pkgs: bool,
    ) -> Result<Vec<&'static str>, Status> {
        if self.gate == Gate::Blocked
            || force != (self.gate == Gate::Force)
            || (keep && !self.keep)
            || (!keep && (skip || pkgs))
            || (skip && !self.skip)
        {
            return Err(Status::Bad);
        }
        Ok([
            (!keep, "-n"),
            (force, "--force"),
            (skip, "-u"),
            (pkgs, "-k"),
            (true, Artifact::Image.path()),
        ]
        .into_iter()
        .filter_map(|(on, arg)| on.then_some(arg))
        .collect())
    }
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
    let md5 = super::hex(&md5.finish());
    Ok(Receipt {
        len,
        md5,
        sha: super::hex(&sha.finalize()),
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

impl Artifact {
    pub fn name(self) -> &'static str {
        match self {
            Self::Backup => "backup",
            Self::Image => "image",
        }
    }
    fn slot(self) -> &'static str {
        match self {
            Self::Backup => "luci-rs-backup",
            Self::Image => "luci-rs-image",
        }
    }
    fn path(self) -> &'static str {
        match self {
            Self::Backup => "/tmp/backup.tar.gz",
            Self::Image => "/tmp/firmware.bin",
        }
    }
    fn authorize(self, bus: &mut impl Call, s: &Session) -> Result<(), Status> {
        authorized(bus, s, "upload")?;
        if !s.has(bus, "file", self.path(), "write") || !s.permits(bus, "file", "remove") {
            return Err(Status::Forbidden);
        }
        Ok(())
    }
    fn current(self) -> Result<String, Status> {
        identity(&std::fs::symlink_metadata(self.path()).map_err(|_| Status::Bad)?)
    }
    fn remove(self, bus: &mut impl Call, s: &Session, id: &str) -> Result<(), Status> {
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

    pub fn receive(
        self,
        page: &Page,
        bus: &mut impl Call,
        s: &Session,
        len: usize,
        expected: Option<[u8; 64]>,
    ) -> Result<Response, Status> {
        self.authorize(bus, s)?;
        if self == Self::Image && !Layout::read(bus, s)?.platform {
            return Err(Status::Bad);
        }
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
            return Ok(result("checksum"));
        }
        file.sync_data().map_err(|_| Status::Unavailable)?;
        let _guard = edit_lock()?;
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
        let checked = self.inspect(page, bus, s, &receipt, &id);
        if checked.is_err() {
            let _ = self.remove(bus, s, &id);
        }
        checked
    }
    fn inspect(
        self,
        page: &Page,
        bus: &mut impl Call,
        s: &Session,
        receipt: &Receipt,
        id: &str,
    ) -> Result<Response, Status> {
        let html = match self {
            Self::Backup => {
                let list = exec(bus, s, "/bin/tar", &["-tzf", self.path()])?;
                if list.code != 0 || list.stdout.trim().is_empty() {
                    self.remove(bus, s, id)?;
                    return Ok(failure(
                        page,
                        "The uploaded backup archive is not readable",
                        &list,
                    ));
                }
                render::restore(page, &list.stdout)
            }
            Self::Image => render::image(
                page,
                receipt,
                &Verdict::inspect(bus, s, receipt.len as u64)?,
            ),
        };
        if self.current()? != id {
            return Err(Status::Bad);
        }
        let key = fresh_token().map_err(Status::Ubus)?;
        self.remember(bus, s, &format!("{key}:{}:{id}", receipt.sha))?;
        Ok(json(object([
            ("state", string(self.name())),
            ("ticket", string(key)),
            ("html", string(html)),
        ])))
    }

    pub fn finish(
        self,
        page: &Page,
        bus: &mut impl Call,
        s: &Session,
        key: &str,
        options: Option<Options>,
    ) -> Result<Response, Status> {
        if !valid_id(key) {
            return Err(Status::Bad);
        }
        let _guard = edit_lock()?;
        self.authorize(bus, s)?;
        let id = self.current()?;
        let marker = self.ticket(bus, s)?;
        let mut fields = marker.splitn(3, ':');
        let (Some(nonce), Some(sha), Some(saved)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err(Status::Bad);
        };
        if key != nonce || id != saved {
            return Err(Status::Bad);
        }
        let file = File::from(
            fs::open(
                self.path(),
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| Status::Bad)?,
        );
        let meta = file.metadata().map_err(|_| Status::Bad)?;
        if identity(&meta)? != id {
            return Err(Status::Bad);
        }
        let len = usize::try_from(meta.len()).map_err(|_| Status::TooLarge)?;
        if digest(&file, io::sink(), len)
            .map_err(|_| Status::Unavailable)?
            .sha
            != sha
        {
            return Err(Status::Bad);
        }
        let args = match (self, &options) {
            (_, None) => Vec::new(),
            (Self::Backup, Some(Options::Restore)) => {
                if !s.has(bus, "file", "/sbin/reboot", "exec") {
                    return Err(Status::Forbidden);
                }
                vec!["--restore-backup", self.path()]
            }
            (
                Self::Image,
                Some(Options::Flash {
                    keep,
                    force,
                    skip,
                    pkgs,
                }),
            ) => Verdict::inspect(bus, s, len as u64)?.args(*keep, *force, *skip, *pkgs)?,
            _ => return Err(Status::Bad),
        };
        // Consume before the first irreversible call, even if its reply
        // is lost. No automatic retries of reset, flash, restore or reboot.
        bus.call(
            "session",
            "unset",
            object([
                ("ubus_rpc_session", string(&s.id)),
                ("keys", Json::Array(vec![string(self.slot())])),
            ]),
        )
        .map_err(Status::Ubus)?;
        if self.current()? != id {
            return Err(Status::Bad);
        }
        if options.is_none() {
            self.remove(bus, s, &id)?;
            return Ok(result("cancel"));
        }
        let v = exec(bus, s, UPGRADE, &args)?;
        match self {
            Self::Backup => {
                if v.code != 0 {
                    return Ok(failure(page, "The restore command failed with code %d", &v));
                }
                let reboot = exec(bus, s, "/sbin/reboot", &[])?;
                if reboot.code != 0 {
                    return Ok(failure(
                        page,
                        "The reboot command failed with code %d",
                        &reboot,
                    ));
                }
                Ok(result("restore"))
            }
            Self::Image => {
                if v.code != 0 {
                    return Ok(failure(
                        page,
                        "The sysupgrade command failed with code %d",
                        &v,
                    ));
                }
                Ok(result("flash"))
            }
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
