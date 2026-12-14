//! All mutable paths under a backing mount are relative to its verified
//! directory fd. Do not follow links or cross bind/submount boundaries.
use crate::mounts::Mount;
use crate::{invalid, require};
use rustix::fs::{self, AtFlags, Dir, FileType, Mode, OFlags, RenameFlags, ResolveFlags};
use rustix::io::Errno;
use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;

const STATE: &str = ".fs_state";
const NEXT: &str = ".owrt-ready-next";
const UPGRADE: &str = "sysupgrade.tgz";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    New,
    Pending,
    Ready,
}

pub(crate) fn dir(parent: &File, name: &CStr) -> io::Result<File> {
    Ok(fs::openat2(
        parent,
        name,
        OFlags::CLOEXEC | OFlags::DIRECTORY,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )?
    .into())
}

pub(crate) fn stat(parent: &File, name: &str) -> io::Result<Option<fs::Stat>> {
    match fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => Ok(Some(st)),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(crate) fn control(dir: &File, name: &str) -> io::Result<Option<Vec<u8>>> {
    let Some(meta) = stat(dir, name)? else {
        return Ok(None);
    };
    require(
        FileType::from_raw_mode(meta.st_mode) == FileType::Symlink
            && meta.st_uid == 0
            && meta.st_nlink == 1,
        "invalid control link",
    )?;
    let mut buffer = [0; 256];
    let len = fs::readlinkat_raw(dir, name, &mut buffer[..])?;
    require(len < buffer.len(), "oversized control link")?;
    Ok(Some(buffer[..len].to_vec()))
}

fn upgrade(dir: &File) -> io::Result<bool> {
    let Some(st) = stat(dir, UPGRADE)? else {
        return Ok(false);
    };
    require(
        FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
            && st.st_uid == 0
            && st.st_nlink == 1,
        "invalid sysupgrade archive",
    )?;
    Ok(true)
}

fn transfer(from: &File, to: &File) -> io::Result<()> {
    require(!upgrade(to)?, "conflicting sysupgrade archives")?;
    fs::renameat_with(from, UPGRADE, to, UPGRADE, RenameFlags::NOREPLACE)?;
    to.sync_all()?;
    from.sync_all()
}

pub(crate) struct Tree(pub File);

impl Tree {
    pub fn open(point: Mount<'_>) -> io::Result<Self> {
        let fd: File = fs::openat2(
            fs::CWD,
            point.target,
            OFlags::CLOEXEC | OFlags::DIRECTORY,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )?
        .into();
        point.check_fd(&fd)?;
        let stat = fd.metadata()?;
        require(
            stat.uid() == 0 && stat.mode() & 0o022 == 0 && point.writable && point.base == "/",
            "untrusted or read-only backing root",
        )?;
        Ok(Self(fd))
    }

    pub fn state(&self) -> io::Result<State> {
        match control(&self.0, STATE)?.as_deref() {
            None => Ok(State::New),
            Some(b"1") => Ok(State::Pending),
            Some(b"2") => Ok(State::Ready),
            _ => Err(invalid("invalid .fs_state")),
        }
    }

    /// Missing and pending state never authorize a purge. A valid existing
    /// upper tree may contain configuration restored before an interruption.
    pub fn begin(&self) -> io::Result<()> {
        if self.state()? == State::New {
            for entry in Dir::read_from(&self.0)? {
                let item = entry?;
                require(
                    matches!(
                        item.file_name().to_bytes(),
                        b"." | b".." | b"sysupgrade.tgz" | b"lost+found" | b"upper" | b"work"
                    ),
                    "unidentified data in uninitialized overlay",
                )?;
            }
            upgrade(&self.0)?;
            self.validate_layout()?;
            fs::symlinkat("1", &self.0, STATE)?;
            self.0.sync_all()?;
        }
        Ok(())
    }

    /// A valid filesystem identity alone does not make an arbitrary
    /// filesystem an OpenWrt overlay. Before acknowledging readiness or
    /// accepting a NEW reset, prove that initialization built both dirs.
    pub fn initialized(&self) -> io::Result<State> {
        let state = self.state()?;
        require(state != State::New, "overlay has not been initialized")?;
        dir(&self.0, c"upper")?;
        dir(&self.0, c"work")?;
        Ok(state)
    }

    pub fn finish(&self) -> io::Result<()> {
        if self.initialized()? == State::Ready {
            return Ok(());
        }
        // Never expose READY before earlier writes have reached the backing
        // filesystem. One atomic rename, no window with .fs_state missing.
        fs::syncfs(&self.0)?;
        match control(&self.0, NEXT)?.as_deref() {
            Some(b"2") => {}
            Some(_) => return Err(invalid("invalid ready transaction")),
            None => fs::symlinkat("2", &self.0, NEXT)?,
        }
        fs::renameat(&self.0, NEXT, &self.0, STATE)?;
        self.0.sync_all()
    }

    pub fn validate_layout(&self) -> io::Result<()> {
        for name in [c"upper", c"work"] {
            if stat(
                &self.0,
                name.to_str().map_err(|_| invalid("bad layout key"))?,
            )?
            .is_some()
            {
                dir(&self.0, name)?;
            }
        }
        Ok(())
    }

    pub fn layout(&self) -> io::Result<()> {
        self.validate_layout()?;
        for name in [c"upper", c"work"] {
            match fs::mkdirat(&self.0, name, Mode::from_raw_mode(0o755)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
        }
        let upper = dir(&self.0, c"upper")?;
        dir(&self.0, c"work")?;
        if upgrade(&self.0)? {
            transfer(&self.0, &upper)?;
        } else {
            upgrade(&upper)?;
        }
        Ok(())
    }

    /// Refuse ambiguous archives before publishing intent, not just at
    /// next boot. Never move a file out of a running overlay's upperdir.
    pub fn check_upgrade(&self) -> io::Result<()> {
        let at_root = upgrade(&self.0)?;
        if stat(&self.0, "upper")?.is_some() {
            let at_upper = upgrade(&dir(&self.0, c"upper")?)?;
            require(!(at_root && at_upper), "conflicting sysupgrade archives")?;
        }
        Ok(())
    }

    /// -k concerns only the upgrade archive the actual preinit hook reads,
    /// not arbitrary nested files with the same basename.
    pub fn preserve_upgrade(&self) -> io::Result<()> {
        let Some(_) = stat(&self.0, "upper")? else {
            upgrade(&self.0)?;
            return Ok(());
        };
        let upper = dir(&self.0, c"upper")?;
        if upgrade(&upper)? {
            transfer(&upper, &self.0)?;
        }
        upgrade(&self.0)?;
        Ok(())
    }
}
