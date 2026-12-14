//! File ownership and resume checks. Only accepted success responses may
//! create or truncate a destination. No implicit filename follows a symlink.
use super::{Failure, Method, Options, Response, Url};
use crate::response::decimal;
use rustix::fs::OFlags;
use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions, symlink_metadata};
use std::io::{self, Write};
use std::num::NonZeroU64;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

pub(super) enum Sink {
    Stdout,
    Discard,
    File(File),
}

impl Write for Sink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        match self {
            Self::Stdout => Ok(rustix::io::write(rustix::stdio::stdout(), data)?),
            Self::Discard => Ok(data.len()),
            Self::File(file) => file.write(data),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::File(file) => file.flush(),
            _ => Ok(()),
        }
    }
}

pub(super) fn filename<'a>(options: &Options<'a>, url: &'a Url) -> &'a OsStr {
    options.output.unwrap_or_else(|| OsStr::new(url.filename()))
}

fn stdout(options: &Options<'_>) -> bool {
    options.output == Some(OsStr::new("-"))
}

pub(super) struct Existing {
    path: PathBuf,
    file: Metadata,
}

impl Existing {
    pub fn inspect(options: &Options<'_>, url: &Url) -> Result<Option<Self>, Failure> {
        if !options.resume || stdout(options) || options.spider {
            return Ok(None);
        }
        let path = options.directory.join(filename(options, url));
        match symlink_metadata(&path) {
            Ok(file) if file.is_file() => Ok(Some(Self { path, file })),
            Ok(_) => Err(Failure::Resume),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(Failure::Open(e)),
        }
    }

    fn same(&self, current: Metadata) -> bool {
        current.is_file()
            && self.file.dev() == current.dev()
            && self.file.ino() == current.ino()
            && self.file.len() == current.len()
            && self.file.mtime() == current.mtime()
            && self.file.mtime_nsec() == current.mtime_nsec()
            && self.file.ctime() == current.ctime()
            && self.file.ctime_nsec() == current.ctime_nsec()
    }

    pub fn range(&self) -> Option<NonZeroU64> {
        NonZeroU64::new(self.file.len())
    }

    pub fn complete(
        &self,
        options: &Options<'_>,
        url: &Url,
        start: NonZeroU64,
        header: &[u8],
    ) -> bool {
        self.path == options.directory.join(filename(options, url))
            && self.range() == Some(start)
            && header.strip_prefix(b"bytes */").and_then(decimal) == Some(start.get())
            && symlink_metadata(&self.path).is_ok_and(|m| self.same(m))
    }
}

pub(super) fn open(
    options: &Options<'_>,
    response: &Response,
    existing: Option<&Existing>,
    append: bool,
) -> Result<Sink, Failure> {
    if options.spider {
        return Ok(Sink::Discard);
    }
    if stdout(options) {
        return Ok(Sink::Stdout);
    }
    let path = options.directory.join(filename(options, response.url()));
    let mut open = OpenOptions::new();
    open.write(true).mode(0o644);
    if options.resume || options.output.is_none() {
        open.custom_flags(OFlags::NOFOLLOW.bits() as i32);
    }
    if let Some(old) = existing.filter(|old| old.path == path) {
        // Check the opened file, not just its name, before changing it.
        let file = open.append(append).open(path).map_err(Failure::Open)?;
        if !old.same(file.metadata().map_err(Failure::Open)?) {
            return Err(Failure::Resume);
        }
        // A resumed HEAD only inspects metadata. Preserve the file even
        // when the server ignores Range and returns 200, not 206.
        if response.sent_method == Method::Head {
            return Ok(Sink::Discard);
        }
        if !append {
            // A full GET replaces the old entity, including any stale tail.
            file.set_len(0).map_err(Failure::Open)?;
        }
        return Ok(Sink::File(file));
    }
    if append {
        return Err(Failure::Resume);
    }
    if options.output.is_none() || options.resume {
        open.create_new(true);
    } else {
        open.create(true).truncate(true);
    }
    open.open(path).map(Sink::File).map_err(Failure::Open)
}

pub(super) fn content_range(response: &Response) -> Result<&[u8], Failure> {
    let mut headers = response.values("content-range");
    let range = headers.next().ok_or(Failure::Resume)?;
    if headers.next().is_some() {
        return Err(Failure::Resume);
    }
    Ok(range)
}

pub(super) fn remaining(range: &[u8], offset: u64) -> Option<u64> {
    let range = std::str::from_utf8(range.strip_prefix(b"bytes ")?).ok()?;
    let (interval, total) = range.split_once('/')?;
    let (begin, end) = interval.split_once('-')?;
    let total = decimal(total.as_bytes())?;
    if decimal(begin.as_bytes())? != offset
        || decimal(end.as_bytes())?.checked_add(1)? != total
        || offset >= total
    {
        return None;
    }
    Some(total - offset)
}
