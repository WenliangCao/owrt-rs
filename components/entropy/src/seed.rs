//! Preinit consumes trusted files as **uncredited** input. S99 publishes
//! only fresh kernel output. Nothing ever writes the input bytes back.
use super::{KernelOutput, Secret, device, fill, kernel_random, kmsg, mounts, send};
use owrt_uci::{Context, OptionValue, Ptr, ops};
use rustix::fs::{
    AtFlags, FileType, FlockOperation, Mode, OFlags, RenameFlags, Stat, fchmod, flock, fstat,
    fsync, open, openat, renameat_with, statat, unlinkat,
};
use rustix::io::{Errno, Result, read, write};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const DEFAULT: &[u8] = b"/etc/urandom.seed";
// End with the release's *-opkg overlay-backup exclusion. A crash
// must not turn a private staging file into a sysupgrade archive entry.
const TEMP: &[u8] = b".owrt-urandom-seed-v1-opkg";
const LENGTH: usize = 512;
enum Persisted {}
type Fresh = Secret<KernelOutput, LENGTH>;

// Bind every UCI lookup to a trusted directory before handing control to
// libuci. In particular a missing /tmp/.uci must stay missing for this
// generation, rather than authorizing a directory appearing mid-lookup.
fn checked(opened: Result<OwnedFd>) -> Result<Option<OwnedFd>> {
    let dir = match opened {
        Ok(dir) => dir,
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e),
    };
    let st = fstat(&dir)?;
    if st.st_uid != 0 || st.st_mode & 0o022 != 0 {
        return Err(Errno::ACCESS);
    }
    Ok(Some(dir))
}

fn config_id(dir: Option<&OwnedFd>) -> Result<Option<Identity>> {
    let Some(dir) = dir else { return Ok(None) };
    let st = match statat(dir, "system", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e),
    };
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile
        || st.st_uid != 0
        || st.st_mode & 0o022 != 0
    {
        return Err(Errno::ACCESS);
    }
    if st.st_size > 256 * 1024 {
        return Err(Errno::OVERFLOW);
    }
    Ok(Some(identity(&st)))
}

fn config_path(dir: Option<&OwnedFd>) -> Result<String> {
    let Some(dir) = dir else {
        return Ok("/dev/null".into());
    };
    let path = format!("/proc/self/fd/{}", dir.as_raw_fd());
    if identity(&rustix::fs::stat(path.as_str())?) != identity(&fstat(dir)?) {
        return Err(Errno::AGAIN);
    }
    Ok(path)
}

fn configured() -> Result<Option<Vec<u8>>> {
    // v0.4.1 provides a root-managed /var -> tmp. Pin run as well as
    // the final uci directory; do not follow a volatile intermediate link.
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let base = checked(open("/etc/config", flags, Mode::empty()))?;
    let overrides = match checked(open("/var/run", flags, Mode::empty()))? {
        None => None,
        Some(run) => checked(openat(run, "uci", flags, Mode::empty()))?,
    };
    let delta = checked(open("/tmp/.uci", flags, Mode::empty()))?;
    let snapshot = || {
        Ok::<_, Errno>((
            config_id(base.as_ref())?,
            config_id(overrides.as_ref())?,
            config_id(delta.as_ref())?,
        ))
    };
    let before = snapshot()?;
    if before.0.is_none() && before.1.is_none() {
        return Ok(None);
    }
    let cancel = AtomicBool::new(false);
    let mut ctx = Context::new();
    ctx.set_io_budget(Duration::from_secs(2), &cancel);
    // Keep the UCI parser, lock and delta ordering. Use a known non-directory
    // for a missing source. The read-only lookup cannot create any files.
    ctx.confdir = config_path(base.as_ref())?;
    ctx.conf2dir = overrides
        .as_ref()
        .map(|dir| config_path(Some(dir)))
        .transpose()?;
    ctx.savedir = config_path(delta.as_ref())?;
    ctx.delta_path = vec![ctx.savedir.clone()];
    let mut ptr = Ptr::default();
    let result = ops::lookup_ptr(
        &mut ctx,
        &mut ptr,
        Some(b"system.@system[0].urandom_seed"),
        true,
    );
    if snapshot()? != before {
        return Err(Errno::AGAIN);
    }
    match result {
        Ok(()) => (),
        Err(owrt_uci::Error::NotFound) => return Ok(None),
        Err(_) => return Err(Errno::INVAL),
    }
    let (Some(p), Some(s), Some(o)) = (ptr.p, ptr.s, ptr.o) else {
        return Ok(None);
    };
    match &ctx.root[p].sections[s].options[o].value {
        OptionValue::Str(v) if v.starts_with(b"/") => {
            path_parts(v)?;
            Ok(Some(v.to_vec()))
        }
        OptionValue::Str(_) => Ok(None),
        OptionValue::List(_) => Err(Errno::INVAL),
    }
}

fn path_parts(path: &[u8]) -> Result<(&[u8], &[u8])> {
    let relative = path.strip_prefix(b"/").ok_or(Errno::INVAL)?;
    if path.len() > 4095
        || path.iter().any(u8::is_ascii_control)
        || relative.split(|c| *c == b'/').any(|part| {
            part.is_empty() || part.len() > 255 || matches!(part, b"." | b"..") || part == TEMP
        })
    {
        return Err(Errno::INVAL);
    }
    Ok(match relative.iter().rposition(|&b| b == b'/') {
        Some(i) => (&relative[..i], &relative[i + 1..]),
        None => (&[], relative),
    })
}

// Reject collisions before looking up the leaf, not after publication.
// Bind mounts can name the same directory through different mount IDs.
// Check the parent inode, not just the spelling of an absolute path. Never
// read, create or clean up another component's control file.
fn check_destination(parent: &Stat, name: &[u8]) -> Result<()> {
    let upgrade = name == b"sysupgrade.tgz";
    if !upgrade && !mounts::control(name) {
        return Ok(());
    }
    let exclude = |at: BorrowedFd<'_>, path: &str| {
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let dir = match openat(at, path, flags, Mode::empty()) {
            Ok(dir) => dir,
            Err(Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e),
        };
        if identity(&fstat(&dir)?) == identity(parent) {
            return Err(Errno::ACCESS);
        }
        Ok(Some(dir))
    };
    if upgrade {
        exclude(rustix::fs::CWD, "/")?;
    }
    if let Some(volume) = exclude(rustix::fs::CWD, "/overlay")?
        && upgrade
    {
        exclude(volume.as_fd(), "upper")?;
    }
    Ok(())
}

fn directory(path: &[u8]) -> Result<(OwnedFd, &[u8])> {
    let (parents, name) = path_parts(path)?;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut dir = open("/", flags, Mode::empty())?;
    for next in parents
        .split(|&b| b == b'/')
        .filter(|p| !p.is_empty())
        .map(Some)
        .chain(std::iter::once(None))
    {
        let st = fstat(&dir)?;
        if st.st_uid != 0 || st.st_mode & 0o022 != 0 {
            return Err(Errno::ACCESS);
        }
        if let Some(part) = next {
            dir = openat(&dir, part, flags, Mode::empty())?;
        } else {
            check_destination(&st, name)?;
        }
    }
    Ok((dir, name))
}

fn trusted(st: &Stat, temporary: bool) -> bool {
    FileType::from_raw_mode(st.st_mode) == FileType::RegularFile
        && st.st_uid == 0
        && st.st_gid == 0
        && st.st_nlink == 1
        && st.st_mode & 0o7777 == 0o600
        && (st.st_size == LENGTH as i64 || temporary && (0..LENGTH as i64).contains(&st.st_size))
}

#[derive(PartialEq, Eq)]
struct Identity(u64, u64);
fn identity(st: &Stat) -> Identity {
    Identity(st.st_dev, st.st_ino)
}

fn inspect(dir: &OwnedFd, name: &[u8]) -> Result<Option<Identity>> {
    match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) if trusted(&st, false) => Ok(Some(identity(&st))),
        Ok(_) => Err(Errno::ACCESS),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(e),
    }
}

fn load_one(path: &[u8], sink: &OwnedFd) -> Result<()> {
    let (dir, name) = directory(path)?;
    let expected = inspect(&dir, name)?.ok_or(Errno::NOENT)?;
    let file = openat(
        &dir,
        name,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NOCTTY,
        Mode::empty(),
    )?;
    let st = fstat(&file)?;
    if !trusted(&st, false) || identity(&st) != expected {
        return Err(Errno::ACCESS);
    }
    let mut seed = Secret::<Persisted, LENGTH>::empty();
    fill(&mut seed.bytes, |b| read(&file, b))?;
    if !trusted(&fstat(&file)?, false) {
        return Err(Errno::IO);
    }
    // A clone, stale file or rollback is not evidence of fresh entropy.
    send(&seed.bytes, |b| write(sink, b))
}

pub(super) fn load() -> i32 {
    let Ok(sink) = device("/dev/urandom", 9) else {
        kmsg(format_args!(
            "urandom-seed: Something is wrong with /dev/urandom\n"
        ));
        return 1;
    };
    let consume = |path: &[u8]| {
        let result = load_one(path, &sink);
        let path = String::from_utf8_lossy(path);
        match result {
            Ok(()) => kmsg(format_args!("urandom-seed: Seeding with {path}\n")),
            Err(Errno::NOENT) => kmsg(format_args!("urandom-seed: Seed file not found ({path})\n")),
            Err(_) => kmsg(format_args!(
                "urandom-seed: Rejected seed or failed I/O ({path})\n"
            )),
        }
        result
    };
    // Default first, before even looking up UCI. A missing first-boot file
    // is normal; it neither blocks the custom seed nor aborts preinit.
    let mut failed = !matches!(consume(DEFAULT), Ok(()) | Err(Errno::NOENT));
    match configured() {
        Ok(Some(path)) if path != DEFAULT => {
            failed |= !matches!(consume(&path), Ok(()) | Err(Errno::NOENT))
        }
        Err(_) => {
            kmsg(format_args!("urandom-seed: invalid seed configuration\n"));
            failed = true;
        }
        _ => (),
    }
    i32::from(failed)
}

// One reserved staging name per trusted directory. Native writers hold
// its nonblocking flock. After process loss a later writer may discard
// only its private, regular, unlinked-to-others, incomplete or full slot.
fn clear_slot(dir: &OwnedFd) -> Result<()> {
    match statat(dir, TEMP, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => Ok(()),
        Ok(st) if trusted(&st, true) => unlinkat(dir, TEMP, AtFlags::empty()),
        _ => Err(Errno::ACCESS),
    }
}

struct Pending<'a> {
    dir: &'a OwnedFd,
    file: OwnedFd,
    owned: Identity,
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if let Ok(st) = statat(self.dir, TEMP, AtFlags::SYMLINK_NOFOLLOW)
            && identity(&st) == self.owned
        {
            let _ = unlinkat(self.dir, TEMP, AtFlags::empty());
        }
    }
}

impl<'a> Pending<'a> {
    fn stage(dir: &'a OwnedFd, fresh: &Fresh) -> Result<Self> {
        clear_slot(dir)?;
        let mode = Mode::RUSR | Mode::WUSR;
        let file = openat(
            dir,
            TEMP,
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            mode,
        )?;
        let owned = identity(&fstat(&file)?);
        let pending = Self { dir, file, owned };
        fchmod(&pending.file, mode)?;
        if !trusted(&fstat(&pending.file)?, true) {
            return Err(Errno::ACCESS);
        }
        send(&fresh.bytes, |b| write(&pending.file, b))?;
        fsync(&pending.file)?;
        Ok(pending)
    }

    fn publish(self, path: &[u8], name: &[u8], original: Option<Identity>) -> Result<()> {
        revalidate(path, self.dir)?;
        if inspect(self.dir, TEMP)?.as_ref() != Some(&self.owned)
            || inspect(self.dir, name)? != original
        {
            return Err(Errno::AGAIN);
        }
        let flags = if original.is_some() {
            RenameFlags::empty()
        } else {
            RenameFlags::NOREPLACE
        };
        renameat_with(self.dir, TEMP, self.dir, name, flags)?;
        // If durability cannot be confirmed after rename, report failure.
        // Never unlink the new complete file or roll back over another writer.
        fsync(self.dir)?;
        revalidate(path, self.dir)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Save {
    RotateConfigured,
    CreateDefault,
}

fn revalidate(path: &[u8], dir: &OwnedFd) -> Result<()> {
    // A held descriptor can still refer to the former layer after a
    // pivot, overmount or directory rename. Never equate it with the path.
    let (current, _) = directory(path)?;
    if identity(&fstat(&current)?) != identity(&fstat(dir)?) || !mounts::same_mount(&current, dir)?
    {
        return Err(Errno::AGAIN);
    }
    mounts::persistent(dir)
}

fn save_one(path: &[u8], action: Save) -> Result<()> {
    let (dir, name) = directory(path)?;
    if action == Save::CreateDefault && inspect(&dir, name)?.is_some() {
        return Ok(());
    }
    mounts::persistent(&dir)?;
    // No locks or on-disk temporaries while getrandom waits for the CRNG.
    let mut fresh = Fresh::empty();
    fill(&mut fresh.bytes, kernel_random)?;
    flock(&dir, FlockOperation::NonBlockingLockExclusive)?;
    revalidate(path, &dir)?;
    let original = inspect(&dir, name)?;
    if action == Save::CreateDefault && original.is_some() {
        return Ok(());
    }
    // Keep the staging descriptor alive through rename.
    let pending = Pending::stage(&dir, &fresh)?;
    drop(fresh);
    pending.publish(path, name, original)?;
    let _ = writeln!(
        io::stdout(),
        "Seed saved ({})",
        String::from_utf8_lossy(path)
    );
    Ok(())
}

fn save_all() -> Result<()> {
    if let Some(path) = configured()? {
        save_one(&path, Save::RotateConfigured)?;
        if path == DEFAULT {
            return Ok(());
        }
    }
    save_one(DEFAULT, Save::CreateDefault)
}

pub(super) fn save() -> i32 {
    if let Err(e) = save_all() {
        let _ = writeln!(io::stderr(), "urandom-seed: {e}\nAn error occured");
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_canonical_absolute_non_reserved_names() {
        for bad in [
            b"".as_slice(),
            b"/",
            b"seed",
            b"/a/../b",
            b"/./b",
            b"//a",
            b"/etc/seed/",
            b"/a//b",
            b"/a\0b",
            b"/a\nb",
            b"/etc/.owrt-urandom-seed-v1-opkg",
        ] {
            assert!(path_parts(bad).is_err());
        }
        assert_eq!(
            path_parts(DEFAULT),
            Ok((b"etc".as_slice(), b"urandom.seed".as_slice()))
        );
        assert_eq!(path_parts(b"/a b"), Ok((b"".as_slice(), b"a b".as_slice())));
        for n in 1..=512 {
            let mut path = vec![b'/'];
            path.extend(std::iter::repeat_n(b'x', n));
            assert_eq!(path_parts(&path).is_ok(), n <= 255);
        }
    }
}
