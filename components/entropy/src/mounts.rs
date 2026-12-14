//! A successful S95done or the existence of /overlay does not establish
//! persistence. Bind decisions to the actual directory's mount, including
//! a custom path on an independent filesystem.
use rustix::fs::{AtFlags, Mode, OFlags, StatxFlags, fstat, open, readlinkat, statat, statx};
use rustix::io::{Errno, Result};
use std::io::{BufRead, BufReader, Read};
use std::os::fd::OwnedFd;

const LIMIT: u64 = 256 * 1024;
const MAX_LINE: u64 = 16 * 1024;
const RESET: &[u8] = b".owrt-reset-v1";
const STATE: &[u8] = b".fs_state";

/// Names owned by fstools in the backing filesystem's root, even before
/// the corresponding state transition has created the directory entry.
pub(super) fn control(name: &[u8]) -> bool {
    matches!(name, RESET | STATE | b".owrt-ready-next")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Backing {
    Direct,
    OverlayVolume,
    OverlayRoot,
}

fn id(dir: &OwnedFd) -> Result<u64> {
    let st = statx(dir, "", AtFlags::EMPTY_PATH, StatxFlags::MNT_ID)?;
    if st.stx_mask & StatxFlags::MNT_ID.bits() == 0 {
        return Err(Errno::NOTSUP);
    }
    Ok(st.stx_mnt_id)
}

pub(super) fn same_mount(left: &OwnedFd, right: &OwnedFd) -> Result<bool> {
    Ok(id(left)? == id(right)?)
}

fn option<'a>(opts: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    opts.split(|&c| c == b',')
        .find_map(|s| s.strip_prefix(name))
}

fn classify(line: &[u8]) -> Option<Backing> {
    let mut fields = line.split(|&c| c == b' ');
    let point = fields.nth(4)?;
    let opts = fields.next()?;
    fields.find(|f| *f == b"-")?;
    let fs = fields.next()?;
    let source = fields.next()?;
    let super_opts = fields.next()?;
    if fields.next().is_some()
        || ![opts, super_opts].into_iter().all(|list| {
            let mut flags = list.split(|&c| c == b',');
            flags.next() == Some(b"rw") && !flags.any(|s| s == b"ro")
        })
    {
        return None;
    }
    match fs {
        b"overlay"
            if source == b"overlayfs:/overlay"
                && option(super_opts, b"upperdir=") == Some(b"/overlay/upper") =>
        {
            Some(Backing::OverlayRoot)
        }
        b"ubifs" | b"jffs2" | b"ext4" | b"f2fs" => Some(if point == b"/overlay" {
            Backing::OverlayVolume
        } else {
            Backing::Direct
        }),
        _ => None,
    }
}

fn lookup(reader: impl Read, mount: u64) -> Result<Backing> {
    // Limit both aggregate I/O and allocations on malformed or unexpectedly
    // large namespaces. Kernel mount IDs are unique in this namespace.
    // These are short records, reopened across several ownership checks.
    // Avoid a fresh 8 KiB allocation for every revalidation; retain the
    // ability to span buffers, bounded before allocating an entire bad line.
    let mut input = BufReader::with_capacity(1024, reader.take(LIMIT));
    let mut line = Vec::new();
    let prefix = format!("{mount} ");
    loop {
        line.clear();
        let size = input
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)
            .map_err(|_| Errno::IO)?;
        if size == 0 {
            return Err(Errno::NODEV);
        }
        if size as u64 > MAX_LINE || line.pop() != Some(b'\n') {
            return Err(Errno::OVERFLOW);
        }
        if line.starts_with(prefix.as_bytes()) {
            return classify(&line).ok_or(Errno::ROFS);
        }
    }
}

fn backing(dir: &OwnedFd) -> Result<Backing> {
    let input = std::fs::File::open("/proc/self/mountinfo").map_err(|_| Errno::IO)?;
    lookup(input, id(dir)?)
}

fn open_dir(name: &str) -> Result<OwnedFd> {
    open(
        name,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
}

fn ready(volume: &OwnedFd) -> Result<()> {
    if backing(volume)? != Backing::OverlayVolume
        || readlinkat(volume, STATE, Vec::new())?.to_bytes() != b"2"
    {
        return Err(Errno::ROFS);
    }
    // A published reset marker can outlive a mounted overlay. Never
    // inspect its payload or treat an I/O/permission error as absence.
    match statat(volume, RESET, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => Ok(()),
        _ => Err(Errno::ROFS),
    }
}

// A different mount ID proves neither independence nor persistence. On
// the supported direct filesystems, the superblock device is common to
// every bind, including a subtree whose directory inode differs. Apply
// the control checks to that whole filesystem, not just its root inode.
fn direct(dir: &OwnedFd) -> Result<()> {
    let volume = match open_dir("/overlay") {
        Ok(volume) => volume,
        Err(Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e),
    };
    if fstat(dir)?.st_dev != fstat(&volume)?.st_dev {
        return Ok(());
    }
    // An ordinary /overlay directory on a direct extroot is not a
    // mounted backing volume. Check this by mount ID, not path or inode.
    if same_mount(&volume, &open_dir("/")?)? {
        return Ok(());
    }
    ready(&volume)
}

pub(super) fn persistent(dir: &OwnedFd) -> Result<()> {
    match backing(dir)? {
        Backing::Direct => direct(dir)?,
        Backing::OverlayRoot => {
            let volume = open_dir("/overlay")?;
            ready(&volume)?;
            let upper = rustix::fs::openat(
                &volume,
                "upper",
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            if id(&upper)? != id(&volume)? {
                return Err(Errno::ROFS);
            }
        }
        Backing::OverlayVolume => {
            let volume = open_dir("/overlay")?;
            ready(&volume)?;
            if !same_mount(&volume, dir)? {
                return Err(Errno::ROFS);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const ROOT: &[u8] = b"12 1 0:7 / / rw,noatime shared:2 - overlay overlayfs:/overlay rw,lowerdir=/,upperdir=/overlay/upper,workdir=/overlay/work\n";
    const VOLUME: &[u8] = b"123 12 0:8 / /overlay rw - ubifs ubi0:rootfs_data rw\n";

    #[test]
    fn exact_mount_id_including_custom_and_transient_storage() {
        let data = [
            ROOT,
            VOLUME,
            b"3 12 0:8 / /mnt/ext rw - ext4 /dev/vda rw\n",
            b"4 12 0:9 / /tmp rw - tmpfs tmpfs rw\n",
        ]
        .concat();
        for (n, want) in [
            (12, Backing::OverlayRoot),
            (123, Backing::OverlayVolume),
            (3, Backing::Direct),
        ] {
            assert_eq!(lookup(data.as_slice(), n), Ok(want));
        }
        for n in [1, 2, 4, 23, 112] {
            assert!(lookup(data.as_slice(), n).is_err());
        }
    }

    #[test]
    fn short_scratch_buffer_never_splits_a_record_or_hides_a_limit() {
        let prefix = b"12 1 0:7 / / rw,noatime ";
        let tail = b" - ext4 /dev/vda rw\n";
        for size in [1023, 1024, 1025, MAX_LINE as usize, MAX_LINE as usize + 1] {
            let mut line = Vec::from(prefix.as_slice());
            line.resize(size - tail.len(), b'x');
            line.extend_from_slice(tail);
            if size as u64 <= MAX_LINE {
                assert_eq!(lookup(line.as_slice(), 12), Ok(Backing::Direct));
            } else {
                assert_eq!(lookup(line.as_slice(), 12), Err(Errno::OVERFLOW));
            }
        }
        let mut table = b"1 x\n".repeat(LIMIT as usize / 4);
        table.extend_from_slice(ROOT);
        assert!(lookup(table.as_slice(), 12).is_err());
    }

    #[test]
    fn fail_closed_on_truncation_read_only_or_wrong_backing() {
        for end in 0..ROOT.len() {
            assert!(lookup(&ROOT[..end], 12).is_err());
        }
        for (field, replacement) in [
            ("rw,noatime", "ro,noatime"),
            ("rw,lowerdir", "ro,lowerdir"),
            ("upperdir=/overlay", "upperdir=/tmp/root"),
            ("overlayfs:/overlay", "overlayfs:/tmp/root"),
            ("- overlay", "- unknown"),
        ] {
            let line = std::str::from_utf8(ROOT)
                .unwrap()
                .replace(field, replacement);
            assert!(lookup(line.as_bytes(), 12).is_err());
        }
        let huge = vec![b'x'; LIMIT as usize + 8];
        assert_eq!(lookup(huge.as_slice(), 1), Err(Errno::OVERFLOW));
    }
}
