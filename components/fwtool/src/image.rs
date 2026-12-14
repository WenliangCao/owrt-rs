//! File ownership, bounded streaming and publication. A tool invocation
//! never retries an operation by dispatching to an alternate implementation.

use crate::crc::Tables;
use crate::format::{self, BLOCK, Kind};
use crate::{Environment, Error, Operation, Request};
use core::ffi::CStr;
use rustix::fd::{AsFd, BorrowedFd as Fd, OwnedFd};
use rustix::fs::{
    FileType, FlockOperation, Mode, OFlags, Stat, fdatasync, flock, fstat, ftruncate, open,
};
use rustix::io::{self, retry_on_intr};

fn open_file(path: &CStr, flags: OFlags) -> io::Result<OwnedFd> {
    retry_on_intr(|| open(path, flags | OFlags::CLOEXEC, Mode::from_raw_mode(0o666)))
}

fn regular(s: &Stat) -> bool {
    FileType::from_raw_mode(s.st_mode) == FileType::RegularFile
}

fn separate(input: &Stat, output: &Stat) -> Result<(), Error> {
    if regular(input) && input.st_dev == output.st_dev && input.st_ino == output.st_ino {
        return Err(Error::Alias);
    }
    Ok(())
}

fn stable(fd: Fd<'_>, before: &Stat, length: u64) -> Result<(), Error> {
    if regular(before) {
        let after = fstat(fd).map_err(|_| Error::Input)?;
        if u64::try_from(after.st_size) != Ok(length)
            || before.st_size != after.st_size
            || before.st_mtime != after.st_mtime
            || before.st_mtime_nsec != after.st_mtime_nsec
            || before.st_ctime != after.st_ctime
            || before.st_ctime_nsec != after.st_ctime_nsec
        {
            return Err(Error::Changed);
        }
    }
    Ok(())
}

fn fill(fd: Fd<'_>, mut dst: &mut [u8]) -> Result<usize, Error> {
    let len = dst.len();
    while !dst.is_empty() {
        let n = retry_on_intr(|| io::read(fd, &mut *dst)).map_err(|_| Error::Input)?;
        if n == 0 {
            break;
        }
        dst = &mut dst[n..];
    }
    Ok(len - dst.len())
}

pub(crate) fn write_all(fd: Fd<'_>, mut data: &[u8]) -> Result<(), Error> {
    while !data.is_empty() {
        let n = retry_on_intr(|| io::write(fd, data)).map_err(|_| Error::Output)?;
        if n == 0 {
            return Err(Error::Output);
        }
        data = &data[n..];
    }
    Ok(())
}

fn sync(fd: Fd<'_>) -> io::Result<()> {
    retry_on_intr(|| fdatasync(fd))
}

fn truncate(fd: Fd<'_>, length: u64) -> io::Result<()> {
    retry_on_intr(|| ftruncate(fd, length))?;
    sync(fd)
}

/// Preserve open handles and hard links. Stage and checksum the entire record
/// first; submit it as one O_APPEND write under a cooperative exclusive lock.
/// Do not truncate over a foreign extension when undoing a short write.
fn publish(fd: Fd<'_>, base: u64, record: &[u8]) -> Result<(), Error> {
    let n = retry_on_intr(|| io::write(fd, record)).map_err(|_| Error::Output)?;
    if n == 0 {
        return Err(Error::Output);
    }
    let complete = n == record.len() && sync(fd).is_ok();
    let size = fstat(fd).map_err(|_| Error::Rollback)?.st_size;
    let end = base.checked_add(n as u64).ok_or(Error::Rollback)?;
    if u64::try_from(size) != Ok(end) {
        return Err(Error::Rollback);
    }
    if !complete {
        truncate(fd, base).map_err(|_| Error::Rollback)?;
        return Err(Error::Output);
    }
    Ok(())
}

fn append(
    image: Fd<'_>,
    original: &Stat,
    input: Fd<'_>,
    source: Option<&Stat>,
    kind: Kind,
) -> Result<(), Error> {
    let mut record = [0; BLOCK];
    let length = fill(input, kind.input(&mut record))?;
    let mut pending = kind.stage(&mut record, length)?;
    if let Some(snapshot) = source {
        stable(input, snapshot, length as u64)?;
    }
    let tables = Tables::new();
    let buffer = pending.scratch();
    let mut crc = !0;
    let mut size = 0u64;
    loop {
        let n = fill(image, buffer)?;
        size = size.checked_add(n as u64).ok_or(Error::Size)?;
        crc = tables.update(crc, &buffer[..n]);
        if n < buffer.len() {
            break;
        }
    }
    // A standalone trailer with no image prefix cannot be extracted by
    // either reader. Never report success for such an append.
    if size == 0 {
        return Err(Error::Data);
    }
    let sealed = pending.seal(&tables, crc);
    stable(image, original, size)?;
    publish(image, size, sealed)
}

struct Extraction<'a> {
    kind: Kind,
    output: Fd<'a>,
    stream: Option<Fd<'a>>,
    truncate: bool,
}

impl Extraction<'_> {
    fn emit(&self, bytes: &[u8]) -> Result<(), Error> {
        if let Some(fd) = self.stream {
            write_all(fd, bytes)?;
        }
        Ok(())
    }

    fn extract(&self, image: Fd<'_>, snapshot: Option<&Stat>) -> Result<(), Error> {
        // The build's strip/sign probes often ask about unannotated images.
        // Never skip checksumming a record, consume stdin out of order or
        // change what -T emits. No seek and only a magic-sized lookahead.
        if self.stream.is_none()
            && let Some(s) = snapshot
            && regular(s)
            && s.st_size > (2 * BLOCK) as i64
        {
            let mut magic = [0; 4];
            let pos = s.st_size as u64 - format::TRAILER as u64;
            if retry_on_intr(|| io::pread(image, &mut magic[..], pos)) == Ok(4)
                && &magic != format::MAGIC
            {
                return Err(Error::Missing);
            }
        }

        let tables = Tables::new();
        let mut crc = !0;
        let mut size = 0u64;
        let mut buffer = [0; 2 * BLOCK];
        let mut start = 0;
        loop {
            let n = fill(image, &mut buffer[start..start + BLOCK])?;
            size = size.checked_add(n as u64).ok_or(Error::Size)?;
            if n < BLOCK {
                // Older block first, at most one rotation per image.
                if start == 0 && size >= BLOCK as u64 {
                    buffer.rotate_left(BLOCK);
                }
                break;
            }
            start = BLOCK - start;
            if size >= (2 * BLOCK) as u64 {
                let expired = &buffer[start..start + BLOCK];
                crc = tables.update(crc, expired);
                self.emit(expired)?;
            }
        }
        let length = if size < BLOCK as u64 {
            size as usize
        } else {
            BLOCK + (size % BLOCK as u64) as usize
        };
        let result = format::find(&buffer[..length], self.kind, &tables, crc);
        if let Some(original) = snapshot {
            stable(image, original, size)?;
        }
        let found = match result {
            Ok(found) => found,
            Err(miss) => {
                for part in miss.emit {
                    self.emit(part)?;
                }
                return Err(miss.reason);
            }
        };
        write_all(self.output, found.payload)?;
        self.emit(found.retained)?;
        for fd in [Some(self.output), self.stream].into_iter().flatten() {
            if regular(&fstat(fd).map_err(|_| Error::Output)?) {
                sync(fd).map_err(|_| Error::Output)?;
            }
        }
        // In-place removal is last: never lose an image suffix on an output
        // error. No name re-resolution between validation and mutation.
        if self.truncate {
            let original = snapshot.ok_or(Error::StdinTruncate)?;
            stable(image, original, size)?;
            let removed = length - found.retained.len();
            let end = size.checked_sub(removed as u64).ok_or(Error::Size)?;
            truncate(image, end).map_err(|_| Error::Mutation)?;
        }
        Ok(())
    }
}

pub(crate) fn run(request: Request<'_>, streams: &mut Environment<'_>) -> Result<(), Error> {
    let Request {
        firmware,
        kind,
        operation,
    } = request;
    let flags = match operation {
        Operation::Append(_) => OFlags::RDWR | OFlags::APPEND,
        Operation::Extract { truncate: true, .. } => OFlags::RDWR,
        Operation::Extract { .. } => OFlags::RDONLY,
    };
    let stdin = firmware == c"-" && matches!(operation, Operation::Extract { .. });
    let file;
    let image = if stdin {
        if flags != OFlags::RDONLY {
            return Err(Error::StdinTruncate);
        }
        streams.input.ok_or(Error::Firmware)?
    } else {
        file = open_file(firmware, flags).map_err(|_| Error::Firmware)?;
        file.as_fd()
    };
    let original = fstat(image).map_err(|_| Error::Firmware)?;
    // A caller can inherit an open diagnostic descriptor for this very
    // image. In that case even reporting a rejected operation would edit it.
    streams.error = streams
        .error
        .filter(|fd| fstat(*fd).is_ok_and(|target| separate(&original, &target).is_ok()));
    if flags != OFlags::RDONLY {
        if !regular(&original) {
            return Err(Error::Mutation);
        }
        flock(image, FlockOperation::NonBlockingLockExclusive).map_err(|_| Error::Changed)?;
    }
    let data;
    match operation {
        Operation::Append(path) => {
            let input = if path == c"-" {
                streams.input.ok_or(Error::Input)?
            } else {
                data = open_file(path, OFlags::RDONLY).map_err(|_| Error::Payload)?;
                data.as_fd()
            };
            let source = fstat(input).map_err(|_| Error::Input)?;
            separate(&original, &source)?;
            append(
                image,
                &original,
                input,
                (path != c"-").then_some(&source),
                kind,
            )
        }
        Operation::Extract {
            output: path,
            truncate,
            stream,
        } => {
            // Validate identity before truncating a named destination.
            let output = if path == c"-" {
                streams.output.ok_or(Error::Output)?
            } else {
                data =
                    open_file(path, OFlags::WRONLY | OFlags::CREATE).map_err(|_| Error::Payload)?;
                data.as_fd()
            };
            let destination = fstat(output).map_err(|_| Error::Output)?;
            separate(&original, &destination)?;
            let stream = if stream {
                let fd = streams.output.ok_or(Error::Output)?;
                let target = fstat(fd).map_err(|_| Error::Output)?;
                separate(&original, &target)?;
                if path != c"-" {
                    separate(&destination, &target)?;
                }
                Some(fd)
            } else {
                None
            };
            if path != c"-" && regular(&destination) {
                retry_on_intr(|| ftruncate(output, 0)).map_err(|_| Error::Output)?;
            }
            Extraction {
                kind,
                output,
                stream,
                truncate,
            }
            .extract(image, (!stdin).then_some(&original))
        }
    }
}
