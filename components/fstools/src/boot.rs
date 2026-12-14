//! Preparation mounts are owned until pivot_root commits. Failed preparation
//! may fall back to RAM only while the original mount tree is still intact.
use crate::discover::{Config, Volume};
use crate::media::Kind;
use crate::mounts::{Snapshot, Table};
use crate::tree::{self, Tree};
use crate::{OVERLAY, RAM, STAGE, invalid, log, require, reset};
use rustix::fs::{self, AtFlags, Mode, OFlags, ResolveFlags, StatxFlags};
use rustix::io::Errno;
use rustix::mount::{self, MountFlags as M, UnmountFlags as U};
use std::ffi::CStr;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

const NEW: &str = "/mnt";
const EXTERNAL: &str = "/tmp/extroot/overlay";
const DIRECT: &str = "/tmp/extroot/mnt";

fn directory(path: &str) -> io::Result<()> {
    fs::openat2(
        fs::CWD,
        path,
        OFlags::PATH | OFlags::CLOEXEC | OFlags::DIRECTORY,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )?;
    Ok(())
}

fn prepare(path: &str) -> io::Result<()> {
    match fs::mkdir(path, Mode::from_raw_mode(0o755)) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(e) => return Err(e.into()),
    }
    directory(path)?;
    let st = std::fs::symlink_metadata(path)?;
    require(
        st.uid() == 0 && st.mode() & 0o022 == 0,
        "untrusted staging directory",
    )
}

fn mount_id(path: &str) -> io::Result<u64> {
    let st = fs::statx(fs::CWD, path, AtFlags::SYMLINK_NOFOLLOW, StatxFlags::MNT_ID)?;
    require(
        st.stx_mask & StatxFlags::MNT_ID.bits() != 0,
        "missing mount identity",
    )?;
    Ok(st.stx_mnt_id)
}

pub(crate) struct Staged {
    path: &'static str,
    id: u64,
    owned: bool,
}

impl Staged {
    fn acquire(path: &'static str) -> io::Result<Self> {
        Ok(Self {
            path,
            id: mount_id(path)?,
            owned: true,
        })
    }

    fn check(&self) -> io::Result<()> {
        require(
            self.owned && self.id == mount_id(self.path)?,
            "mount replaced",
        )
    }

    fn relocate(&mut self, to: &'static str) -> io::Result<()> {
        directory(to)?;
        self.check()?;
        mount::mount_move(self.path, to)?;
        self.path = to;
        self.check()
    }

    pub fn release(&mut self) -> io::Result<()> {
        if self.owned {
            self.check()?;
            mount::unmount(self.path, U::empty())?;
            self.owned = false;
        }
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Err(e) = self.release() {
            log(format_args!("fstools: mount cleanup failed: {e}"));
        }
    }
}

/// An active overlay already proves kernel support. For an offline
/// operation, check before first creation, request or consumption. This
/// does not promise that a subsequent mount will succeed.
pub(crate) fn require_overlay() -> io::Result<()> {
    let list = crate::read("/proc/filesystems", 65536)?;
    require(
        list.lines()
            .any(|line| line.split_ascii_whitespace().next_back() == Some("overlay")),
        "overlay filesystem unavailable",
    )
}

pub(crate) fn stage(volume: &Volume, cfg: &Config) -> io::Result<Staged> {
    if volume.needs_initialization() {
        require_overlay()?;
    }
    prepare(STAGE)?;
    let view = Snapshot::capture()?;
    let table = view.table()?;
    require(
        table.find(STAGE)?.is_none(),
        "occupied overlay staging point",
    )?;
    volume.ensure_unmounted(&table)?;
    let kind = volume.kind();
    let options = (kind == Kind::F2fs && cfg.zstd).then_some(c"compress_algorithm=zstd:3");
    let result = mount::mount(volume.path(), STAGE, kind.name(), M::NOATIME, options);
    if options.is_some() && result.is_err() {
        volume.ensure_unmounted(&Snapshot::capture()?.table()?)?;
        mount::mount(volume.path(), STAGE, kind.name(), M::NOATIME, None)?;
    } else {
        result?;
    }
    Staged::acquire(STAGE)
}

fn pivot(root: &mut Staged, upper: Option<&mut Staged>) -> io::Result<()> {
    root.check()?;
    let view = Snapshot::capture()?;
    let table = view.table()?;
    let mut moves = Vec::new();
    for path in ["/dev", "/tmp", "/sys", "/overlay"] {
        if let Some(point) = table.find(path)? {
            require(!point.shared, "shared mount cannot be moved")?;
            directory(&format!("/mnt{path}"))?;
            moves.push((point.id, format!("/rom{path}"), path));
        }
    }
    directory("/mnt/rom")?;
    directory("/mnt/proc")?;
    let proc = table.get("/proc")?;
    require(
        proc.kind == "proc" && !proc.shared,
        "incompatible proc mount",
    )?;
    mount::mount_move("/proc", "/mnt/proc")?;
    if let Err(error) = rustix::process::pivot_root(NEW, "/mnt/rom") {
        mount::mount_move("/mnt/proc", "/proc")?;
        return Err(error.into());
    }
    // Commit point. Failure from here cannot enter a second pivot or
    // unmount the backing storage of the newly active root.
    root.owned = false;
    if let Some(upper) = upper {
        upper.owned = false;
    }
    let mut failure = None;
    for (id, old, new) in moves {
        let result = mount_id(&old).and_then(|current| {
            require(id == current, "mount changed during pivot")?;
            mount::mount_move(&old, new)?;
            Ok(())
        });
        if let Err(e) = result {
            log(format_args!("fstools: restore {new}: {e}"));
            failure.get_or_insert(e);
        }
    }
    failure.map_or(Ok(()), Err)
}

fn attach(backing: &mut Staged) -> io::Result<()> {
    backing.check()?;
    let view = Snapshot::capture()?;
    let table = view.table()?;
    require(table.find(NEW)?.is_none(), "new root already occupied")?;
    let point = table.get(backing.path)?;
    require(point.id == backing.id, "backing mount changed")?;
    let tree = Tree::open(point)?;
    if tree::stat(&tree.0, "upper")?.is_none() && Path::new("/sbin/restorecon").try_exists()? {
        require(
            Command::new("/sbin/restorecon")
                .arg(backing.path)
                .status()?
                .success(),
            "restorecon failed",
        )?;
    }
    tree.layout()?;
    let (source, options) = match backing.path {
        OVERLAY => (
            "overlayfs:/overlay",
            c"lowerdir=/,upperdir=/overlay/upper,workdir=/overlay/work",
        ),
        RAM => (
            "overlayfs:/tmp/root",
            c"lowerdir=/,upperdir=/tmp/root/upper,workdir=/tmp/root/work",
        ),
        _ => return Err(invalid("unexpected overlay location")),
    };
    directory(NEW)?;
    backing.check()?;
    mount::mount(source, NEW, "overlay", M::NOATIME, Some(options))?;
    let mut root = Staged::acquire(NEW)?;
    pivot(&mut root, Some(backing))
}

fn preflight(table: &Table<'_>) -> io::Result<()> {
    let root = table.get("/")?;
    require(
        root.kind != "overlay" && !root.shared && !table.get("/tmp")?.shared,
        "unsupported root or mount propagation",
    )?;
    for target in [NEW, STAGE, OVERLAY, RAM, DIRECT, EXTERNAL] {
        require(
            table.find(target)?.is_none(),
            "reserved boot mount occupied",
        )?;
    }
    for path in ["/proc", "/dev", "/tmp", "/sys", "/mnt", "/overlay", "/rom"] {
        directory(path)?;
    }
    Ok(())
}

pub(crate) fn ram() -> io::Result<()> {
    let view = Snapshot::capture()?;
    let table = view.table()?;
    if table.active()? == Some(RAM) {
        return Ok(());
    }
    preflight(&table)?;
    prepare(RAM)?;
    mount::mount("tmpfs", RAM, "tmpfs", M::NOATIME, Some(c"mode=0755"))?;
    attach(&mut Staged::acquire(RAM)?)
}

fn helper(prefix: &str) -> io::Result<Option<String>> {
    for name in [
        format!("{prefix}/upper/sbin/block"),
        format!("{prefix}/sbin/block"),
    ]
    .into_iter()
    .chain((!prefix.is_empty()).then(|| "/sbin/block".to_owned()))
    {
        match std::fs::symlink_metadata(&name) {
            Ok(m) => {
                require(
                    m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0,
                    "untrusted block helper",
                )?;
                let parent = Path::new(&name)
                    .parent()
                    .and_then(Path::to_str)
                    .ok_or_else(|| invalid("bad block path"))?;
                directory(parent)?;
                return Ok(Some(name));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

/// Keep block's configuration and UCI semantics in block, not a second
/// parser. Module loading uses the same /sbin/kmodloader contract as init.
/// LD_LIBRARY_PATH is scoped to these children; never mutate preinit's env.
fn extroot(prefix: &str) -> io::Result<bool> {
    let Some(block) = helper(prefix)? else {
        return Ok(false);
    };
    let view = Snapshot::capture()?;
    let table = view.table()?;
    require(
        table.find(DIRECT)?.is_none() && table.find(EXTERNAL)?.is_none(),
        "old extroot mounts exist",
    )?;
    prepare("/tmp/extroot")?;
    let mut helper = Command::new(block);
    for base in [format!("{prefix}/upper"), prefix.to_owned()] {
        let lib = format!("{base}/lib");
        if !Path::new(&lib).is_dir() {
            continue;
        }
        directory(&lib)?;
        helper.env("LD_LIBRARY_PATH", &lib);
        let status = Command::new("/sbin/kmodloader")
            .arg(format!("{base}/etc/modules-boot.d/"))
            .env("LD_LIBRARY_PATH", &lib)
            .status();
        if !status.is_ok_and(|s| s.success()) {
            log(format_args!(
                "fstools: optional extroot modules unavailable"
            ));
        }
        break;
    }
    let status = helper.arg("extroot").status();
    let after = Snapshot::capture()?;
    let mounts = after.table()?;
    let target = match (mounts.find(DIRECT)?, mounts.find(EXTERNAL)?) {
        (None, None) => return Ok(false),
        (Some(m), None) | (None, Some(m)) => m,
        _ => return Err(invalid("conflicting extroot mounts")),
    };
    let direct = target.target == DIRECT;
    let mut staged = Staged::acquire(if direct { DIRECT } else { EXTERNAL })?;
    if !status.is_ok_and(|s| s.success()) {
        staged.release()?;
        return Ok(false);
    }
    mounts.exclusive(target)?;
    if direct {
        if mounts.get("/")?.writable {
            mount::mount_remount("/", M::NOATIME | M::RDONLY, "")?;
        }
        for path in ["proc", "dev", "sys", "tmp", "rom"] {
            let target = format!("{DIRECT}/{path}");
            if path == "tmp" && Path::new(&target).try_exists()? {
                directory(&target)?;
                let stat = std::fs::symlink_metadata(&target)?;
                require(
                    stat.uid() == 0 && (stat.mode() & 0o022 == 0 || stat.mode() & 0o1000 != 0),
                    "untrusted external tmp",
                )?;
            } else {
                prepare(&target)?;
            }
        }
        staged.relocate(NEW)?;
        pivot(&mut staged, None)?;
    } else {
        staged.relocate(OVERLAY)?;
        attach(&mut staged)?;
    }
    Ok(true)
}

fn prepare_root(table: &Table<'_>, opts: &CStr) -> io::Result<()> {
    let cfg = Config::load()?;
    // Even a ROM block helper may probe and mount rootfs_data itself.
    // Unknown internal media must not reach it via an error fallback.
    let data = Volume::find(table, &cfg, true)?;
    let root = table.get("/")?;
    let writable_root = data.is_none() && matches!(root.kind, "ext4" | "f2fs");
    if writable_root {
        mount::mount_remount("/", M::NOATIME, opts)?;
    }
    if extroot("")? || writable_root {
        return Ok(());
    }
    let volume = data.ok_or_else(|| invalid("internal data volume not found"))?;
    let mut backing = stage(&volume, &cfg)?;
    {
        let records = Snapshot::capture()?;
        let current = records.table()?;
        reset::consume(&current, &volume)?;
        let root = Tree::open(current.get(STAGE)?)?;
        root.state()?;
        root.validate_layout()?;
    }
    if extroot(STAGE)? {
        backing.release()?;
        return Ok(());
    }
    let latest = Snapshot::capture()?;
    let point = latest.table()?.get(STAGE)?;
    require(
        volume.matches(point) && point.id == backing.id,
        "changed internal mount",
    )?;
    Tree::open(point)?.begin()?;
    backing.relocate(OVERLAY)?;
    attach(&mut backing)
}

pub(crate) fn start(opts: &CStr) -> io::Result<()> {
    let before = Snapshot::capture()?;
    let table = before.table()?;
    if table.active()?.is_some() {
        return Ok(());
    }
    preflight(&table)?;
    if let Err(error) = prepare_root(&table, opts) {
        // Mount failures do not imply an empty volume, permission to format,
        // or permission to launch the old destructive implementation.
        log(format_args!(
            "fstools: persistent root unavailable: {error}"
        ));
        let after = Snapshot::capture()?;
        let check = after.table()?;
        for name in ["/", "/proc", "/dev", "/sys", "/tmp"] {
            if table.get(name)?.id != check.get(name)?.id {
                return Err(error);
            }
        }
        log(format_args!("fstools: using a temporary RAM overlay"));
        return ram();
    }
    Ok(())
}

pub(crate) fn done() -> io::Result<()> {
    let view = Snapshot::capture()?;
    let table = view.table()?;
    match table.active()? {
        Some(OVERLAY) => {
            let mount = table.get(OVERLAY)?;
            let Some(volume) = Volume::find(&table, &Config::load()?, false)? else {
                return Err(invalid("external or unidentified overlay"));
            };
            require(volume.matches(mount), "not the active internal data volume")?;
            table.exclusive(mount)?;
            let tree = Tree::open(mount)?;
            require(!reset::requested(&tree)?, "factory reset pending")?;
            tree.finish()
        }
        Some(RAM) => Err(invalid(
            "RAM overlay is temporary; retry persistent boot after recovery",
        )),
        _ => Err(invalid("no internal overlay to finalize")),
    }
}
