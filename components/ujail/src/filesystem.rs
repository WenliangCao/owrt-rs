//! Child-only filesystem construction. A transient mount in a private namespace
//! replaces a named host scratch directory: even SIGKILL leaves no /tmp debris.
//! Source FDs are pinned before staging. Every created path is anchored below
//! the selected root, without a symlink walk or a generic mkdir -p on a bind.
use crate::{
    Result, bad,
    discover::{fd_path, pin},
    mount_plan::{Device, Layer, Mount, Root, Source},
};
use owrt_platform::procd::jail::restrict_mount;
use rustix::fs::{self, AtFlags, FileType, Mode, OFlags as O, ResolveFlags as Resolve};
use rustix::mount::{
    self, MountFlags as M, MountPropagationFlags as Prop, MoveMountFlags as Move,
    OpenTreeFlags as Tree,
};
use rustix::process::{self, Gid, Uid};
use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};

const ROOT: &str = "/tmp/root";

pub(super) fn tree(file: &File, flags: M) -> Result<OwnedFd> {
    let recursive = flags.contains(M::REC);
    let mut op = Tree::OPEN_TREE_CLONE | Tree::OPEN_TREE_CLOEXEC | Tree::AT_EMPTY_PATH;
    if recursive {
        op |= Tree::AT_RECURSIVE;
    }
    let mount = mount::open_tree(file, "", op).map_err(|e| bad(format!("open_tree: {e}")))?;
    restrict_mount(mount.as_fd(), flags, recursive)
        .map_err(|e| bad(format!("mount_setattr: {e}")))?;
    Ok(mount)
}
fn attach(mount: impl AsFd, target: &File) -> Result<()> {
    mount::move_mount(
        mount,
        "",
        target,
        "",
        Move::MOVE_MOUNT_F_EMPTY_PATH | Move::MOVE_MOUNT_T_EMPTY_PATH,
    )
    .map_err(|e| bad(format!("move_mount: {e}")))?;
    Ok(())
}
fn tmpfs(target: &str, options: &str) -> Result<()> {
    let data = CString::new(options)?;
    mount::mount("tmpfs", target, "tmpfs", M::NOATIME, Some(data.as_c_str()))?;
    Ok(())
}

fn lookup(root: &File, path: &Path) -> Result<File> {
    Ok(fs::openat2(
        root,
        path,
        O::CLOEXEC | O::PATH,
        Mode::empty(),
        Resolve::IN_ROOT | Resolve::NO_SYMLINKS | Resolve::NO_MAGICLINKS,
    )?
    .into())
}

fn directory(root: &File, path: &Path) -> Result<File> {
    if path == Path::new("/") {
        return root.try_clone();
    }
    let mut dir = root.try_clone()?;
    for part in path.components() {
        let std::path::Component::Normal(name) = part else {
            if part == std::path::Component::RootDir {
                continue;
            }
            return Err(bad("invalid path component"));
        };
        match fs::mkdirat(&dir, name, Mode::from_bits_retain(0o755)) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => (),
            Err(e) => return Err(e.into()),
        }
        dir = fs::openat(
            &dir,
            name,
            O::DIRECTORY | O::NOFOLLOW | O::PATH | O::CLOEXEC,
            Mode::empty(),
        )?
        .into();
    }
    Ok(dir)
}
fn target(root: &File, path: &Path, dir: bool, can_create: bool) -> Result<File> {
    match lookup(root, path) {
        Ok(f) if f.metadata()?.is_dir() == dir => return Ok(f),
        Ok(_) => return Err(bad("mountpoint type mismatch")),
        Err(e) if can_create && e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    if dir {
        return directory(root, path);
    }
    let parent = directory(root, path.parent().ok_or_else(|| bad("mount parent"))?)?;
    let leaf = path.file_name().ok_or_else(|| bad("mount target"))?;
    Ok(fs::openat(
        &parent,
        leaf,
        O::CLOEXEC | O::CREATE | O::EXCL | O::NOFOLLOW | O::WRONLY,
        Mode::from_bits_retain(0o644),
    )?
    .into())
}

fn setup_root(external: Option<File>, overlay: Option<Layer>) -> Result<File> {
    mount::mount_change("/", Prop::PRIVATE | Prop::REC)?;
    // No directory in the host filesystem is created, modified or removed.
    tmpfs("/tmp", "mode=0700,size=1m")?;
    std::fs::create_dir(ROOT)?;
    match external {
        Some(file) => attach(file, &pin(Path::new(ROOT))?)?,
        None => tmpfs(ROOT, "mode=0755")?,
    }
    if let Some(layer) = overlay {
        let dir = "/tmp/layer";
        std::fs::create_dir(dir)?;
        match layer {
            Layer::Temporary(size) => tmpfs(dir, &format!("mode=0755,size={size}"))?,
            Layer::Persistent(file) => attach(file, &pin(Path::new(dir))?)?,
        }
        let base = pin(Path::new(dir))?;
        let upper = directory(&base, Path::new("upper"))?;
        let work = directory(&base, Path::new("work"))?;
        let data = CString::new(format!(
            "lowerdir={ROOT},upperdir={},workdir={}",
            fd_path(&upper),
            fd_path(&work)
        ))?;
        mount::mount(
            "overlay",
            ROOT,
            "overlay",
            M::NOATIME,
            Some(data.as_c_str()),
        )?;
    }
    pin(Path::new(ROOT))
}

fn install(root: &File, path: &Path, m: &Mount, can_create: bool) -> Result<()> {
    let dir = match &m.source {
        Source::Bind(f) => f.metadata()?.is_dir(),
        Source::Filesystem { .. } => true,
    };
    let slot = target(root, path, dir, can_create)
        .map_err(|e| io::Error::new(e.kind(), format!("target: {e}")))?;
    match &m.source {
        Source::Bind(file) => attach(file, &slot)?,
        Source::Filesystem { name, kind, data } => {
            mount::mount(
                name.as_str(),
                fd_path(&slot),
                kind.as_str(),
                m.flags,
                Some(data.as_c_str()),
            )?;
        }
    }
    if !m.propagation.is_empty() {
        mount::mount_change(fd_path(&lookup(root, path)?), m.propagation)?;
    }
    Ok(())
}

fn make_device(root: &File, d: Device) -> Result<()> {
    let dir = directory(root, d.path.parent().ok_or_else(|| bad("device parent"))?)?;
    let name = d.path.file_name().ok_or_else(|| bad("device name"))?;
    fs::mknodat(&dir, name, d.kind, Mode::from_bits_retain(d.mode), d.number)?;
    if d.uid != 0 || d.gid != 0 {
        fs::chownat(
            &dir,
            name,
            Some(Uid::from_raw(d.uid)),
            Some(Gid::from_raw(d.gid)),
            AtFlags::SYMLINK_NOFOLLOW,
        )?;
    }
    Ok(())
}

fn devices(root: &File, specs: Vec<Device>, binds: &BTreeSet<PathBuf>, userns: bool) -> Result<()> {
    let mut configured = BTreeSet::new();
    for spec in specs {
        if spec.path.ancestors().any(|p| binds.contains(p)) {
            return Err(bad("cannot create device on host bind"));
        }
        configured.insert(spec.path.clone());
        make_device(root, spec)?;
    }
    for (name, major, minor) in [
        ("null", 1, 3),
        ("zero", 1, 5),
        ("full", 1, 7),
        ("random", 1, 8),
        ("urandom", 1, 9),
        ("tty", 5, 0),
    ] {
        let path = Path::new("/dev").join(name);
        // Do not introduce new access to host devices in a user namespace.
        // Linux disallows implicit default mknods there. Explicit devices
        // above and explicit device binds always remain mandatory.
        if userns || configured.contains(&path) || binds.contains(&path) {
            continue;
        }
        let (mode, gid) = if name == "tty" {
            (0o660, 5)
        } else {
            (0o666, 0)
        };
        make_device(
            root,
            Device {
                path,
                kind: FileType::CharacterDevice,
                number: fs::makedev(major, minor),
                mode,
                uid: 0,
                gid,
            },
        )?;
    }
    let dev = lookup(root, Path::new("/dev"))?;
    for (name, dest) in [
        ("ptmx", "/dev/pts/ptmx"),
        ("fd", "/proc/self/fd"),
        ("stdin", "/proc/self/fd/0"),
        ("stdout", "/proc/self/fd/1"),
        ("stderr", "/proc/self/fd/2"),
    ] {
        if !binds.contains(&Path::new("/dev").join(name)) {
            fs::symlinkat(dest, &dev, name)?;
        }
    }
    Ok(())
}

fn restrictions(
    root: &File,
    paths: BTreeSet<PathBuf>,
    masks: BTreeSet<PathBuf>,
    network: bool,
) -> Result<()> {
    for path in paths {
        let fd = match lookup(root, &path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound && path != Path::new("/proc/sys") => {
                continue;
            }
            Err(e) => return Err(e),
        };
        let net = Path::new("/proc/sys/net");
        let writable = if network && path == Path::new("/proc/sys") {
            Some(tree(&lookup(root, net)?, M::empty())?)
        } else {
            None
        };
        let flags = if fd.metadata()?.is_dir() {
            M::RDONLY | M::REC
        } else {
            M::RDONLY
        };
        attach(tree(&fd, flags)?, &fd)?;
        if let Some(m) = writable {
            attach(m, &lookup(root, net)?)?;
        }
    }
    let mut empty = None;
    for path in masks {
        let fd = match lookup(root, &path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let flags = M::RDONLY | M::NOSUID | M::NOEXEC;
        if fd.metadata()?.is_dir() {
            mount::mount(
                "tmpfs",
                fd_path(&fd),
                "tmpfs",
                flags | M::NODEV,
                Some(c"size=4k,mode=000"),
            )?;
        } else {
            // Same observable file type, mode and length as the pinned
            // implementation. The empty inode lives only on our private tmpfs.
            let zero = match &empty {
                Some(file) => file,
                None => empty.insert(File::from(fs::open(
                    "/tmp/mask",
                    O::CREATE | O::EXCL | O::CLOEXEC | O::NOFOLLOW | O::RDONLY,
                    Mode::empty(),
                )?)),
            };
            attach(tree(zero, flags | M::NODEV)?, &fd)?;
        }
    }
    Ok(())
}

pub struct Prepared {
    file: File,
    readonly: bool,
    propagation: Prop,
    mask: Mode,
}
impl Root {
    pub fn stage(self) -> Result<Prepared> {
        let mask = process::umask(Mode::empty());
        let root = setup_root(self.external, self.overlay)?;
        let mut binds = BTreeSet::new();
        for (path, m) in self.mounts {
            let under_bind = path.ancestors().any(|p| binds.contains(p));
            if path == Path::new("/dev")
                && !matches!(&m.source,Source::Filesystem{kind,..} if kind=="tmpfs")
            {
                return Err(bad("device creation needs private tmpfs"));
            }
            if let Err(e) = install(&root, &path, &m, !under_bind) {
                if m.optional
                    && (e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(19))
                {
                    continue;
                }
                return Err(io::Error::new(
                    e.kind(),
                    format!("mount {}: {e}", path.display()),
                ));
            }
            if let Source::Bind(_) = m.source {
                binds.insert(path);
            }
        }
        if let Some(f) = self.terminal {
            rustix::stdio::dup2_stdin(&f)?;
            rustix::stdio::dup2_stdout(&f)?;
            rustix::stdio::dup2_stderr(&f)?;
        }
        devices(&root, self.devices, &binds, self.userns)?;
        if self.network {
            if binds.contains(Path::new("/etc")) {
                return Err(bad("network resolver inside host bind"));
            }
            let etc = match lookup(&root, Path::new("/etc")) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    directory(&root, Path::new("/etc"))?
                }
                Err(e) => return Err(e),
            };
            let dest = "../dev/resolv.conf.d/resolv.conf.auto";
            match fs::readlinkat(&etc, "resolv.conf", Vec::new()) {
                Ok(s) if s.as_bytes() == dest.as_bytes() => (),
                Ok(_) => return Err(bad("conflicting resolver link")),
                Err(rustix::io::Errno::NOENT) => fs::symlinkat(dest, &etc, "resolv.conf")?,
                Err(e) => return Err(e.into()),
            }
        }
        restrictions(
            &root,
            self.readonly_paths,
            self.masks,
            self.writable_net_sysctl,
        )?;
        process::fchdir(&root)?;
        Ok(Prepared {
            file: root,
            readonly: self.readonly,
            propagation: self.propagation,
            mask,
        })
    }
}
impl Prepared {
    pub fn enter(self) -> Result<()> {
        // Pin both operations to the same directory even after a hook changed cwd.
        process::fchdir(&self.file)?;
        process::pivot_root(".", ".")?;
        mount::unmount(".", mount::UnmountFlags::DETACH)?;
        process::chdir("/")?;
        if self.readonly {
            restrict_mount(self.file.as_fd(), M::RDONLY, false)?;
        }
        mount::mount_change("/", self.propagation)?;
        process::umask(self.mask);
        Ok(())
    }
}
