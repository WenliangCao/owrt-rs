//! Mount preparation is independent of task creation. All host bind sources
//! are pinned before hiding the host in the child's private mount namespace.
use crate::{
    Result, bad,
    cli::{Args, Bind, Overlay},
    discover::{pin, resolve},
    namespace::Kind,
    policy::{Object, absolute},
};
use owrt_ubus::json::Json;
use rustix::mount::{MountFlags as M, MountPropagationFlags as Prop};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

pub enum Source {
    Bind(File),
    Filesystem {
        name: String,
        kind: String,
        data: CString,
    },
}
pub struct Mount {
    pub source: Source,
    pub flags: M,
    pub propagation: Prop,
    pub optional: bool,
}
pub struct Root {
    pub external: Option<File>,
    pub terminal: Option<File>,
    pub overlay: Option<Layer>,
    pub readonly: bool,
    pub network: bool,
    pub userns: bool,
    pub writable_net_sysctl: bool,
    pub propagation: Prop,
    pub mounts: BTreeMap<PathBuf, Mount>,
    pub readonly_paths: BTreeSet<PathBuf>,
    pub masks: BTreeSet<PathBuf>,
    pub devices: Vec<Device>,
}
pub enum Layer {
    Temporary(String),
    Persistent(File),
}

pub struct Device {
    pub path: PathBuf,
    pub kind: rustix::fs::FileType,
    pub number: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
}

impl Device {
    fn parse(json: &Json) -> Result<Self> {
        use rustix::fs::{FileType, makedev};
        let d = Object::new(
            json,
            &["path", "type", "major", "minor", "fileMode", "uid", "gid"],
        )?;
        let path = d.path("path")?;
        if !path.starts_with("/dev") || path == Path::new("/dev") {
            return Err(bad("device must be under /dev/"));
        }
        let kind = match d.text("type")? {
            "c" | "u" => FileType::CharacterDevice,
            "b" => FileType::BlockDevice,
            "p" => FileType::Fifo,
            _ => return Err(bad("unknown device type")),
        };
        let number = if kind == FileType::Fifo {
            0
        } else {
            let major = crate::policy::int(d.need("major")?)?;
            let minor = crate::policy::int(d.need("minor")?)?;
            if major >= 4096 || minor >= 1 << 20 {
                return Err(bad("device number range"));
            }
            makedev(major, minor)
        };
        let mode = d.number("fileMode")?.unwrap_or(0o600);
        let uid = d.number("uid")?.unwrap_or(0);
        let gid = d.number("gid")?.unwrap_or(0);
        if mode > 0o777 || uid == u32::MAX || gid == u32::MAX {
            return Err(bad("bad device mode or owner"));
        }
        Ok(Self {
            path,
            kind,
            number,
            mode,
            uid,
            gid,
        })
    }
}
pub fn propagation(s: &str) -> Result<Prop> {
    let (kind, rec) = match s.strip_prefix('r') {
        Some(rest) => (rest, Prop::REC),
        None => (s, Prop::empty()),
    };
    let mode = match kind {
        "private" => Prop::PRIVATE,
        "shared" => Prop::SHARED,
        "slave" => Prop::DOWNSTREAM,
        "unbindable" => Prop::UNBINDABLE,
        _ => return Err(bad("invalid mount propagation")),
    };
    Ok(mode | rec)
}
struct Options {
    flags: M,
    propagation: Prop,
    optional: bool,
    data: CString,
    remount: bool,
}
fn options(values: Vec<&str>) -> Result<Options> {
    let mut flags = M::empty();
    let mut prop = Prop::empty();
    let mut data = Vec::new();
    let (mut optional, mut remount) = (false, false);
    for s in values {
        let (bit, enable) = match s {
            "bind" => {
                flags.insert(M::BIND);
                continue;
            }
            "rbind" => {
                flags.insert(M::BIND | M::REC);
                continue;
            }
            "ro" | "rw" => (M::RDONLY, s == "ro"),
            "sync" | "async" => (M::SYNCHRONOUS, s == "sync"),
            "atime" | "noatime" => (M::NOATIME, s == "noatime"),
            "dev" | "nodev" => (M::NODEV, s == "nodev"),
            "iversion" | "noiversion" => (M::from_bits_retain(1 << 23), s == "iversion"),
            "diratime" | "nodiratime" => (M::NODIRATIME, s == "nodiratime"),
            "dirsync" => (M::DIRSYNC, true),
            "exec" | "noexec" => (M::NOEXEC, s == "noexec"),
            "mand" | "nomand" => (M::from_bits_retain(64), s == "mand"),
            "relatime" | "norelatime" => (M::RELATIME, s == "relatime"),
            "strictatime" | "nostrictatime" => (M::STRICTATIME, s == "strictatime"),
            "lazytime" | "nolazytime" => (M::LAZYTIME, s == "lazytime"),
            "suid" | "nosuid" => (M::NOSUID, s == "nosuid"),
            "remount" => {
                remount = true;
                continue;
            }
            "nofail" => {
                optional = true;
                continue;
            }
            "defaults" | "auto" | "noauto" | "user" | "nouser" | "_netdev" => continue,
            opt if propagation(opt).is_ok() => {
                if !prop.is_empty() {
                    return Err(bad("conflicting propagation"));
                }
                prop = propagation(opt)?;
                continue;
            }
            opt => {
                if opt.is_empty() || opt.contains(',') {
                    return Err(bad("invalid filesystem option"));
                }
                data.push(opt);
                continue;
            }
        };
        flags.set(bit, enable);
    }
    let raw = data.join(",");
    if raw.len() >= 4096 {
        return Err(bad("mount data exceeds one page"));
    }
    Ok(Options {
        flags,
        propagation: prop,
        optional,
        data: CString::new(raw)?,
        remount,
    })
}

fn host_directory(path: &Path) -> Result<File> {
    let fd = pin(path)?;
    if !fd.metadata()?.is_dir() {
        return Err(bad("expected directory"));
    }
    Ok(fd)
}
impl Root {
    fn put(&mut self, path: PathBuf, mut mount: Mount) -> Result<()> {
        // open_tree(CLONE) must run in the namespace owning the source.
        // Transfer an already-detached, already-restricted mount to the child.
        if let Source::Bind(fd) = &mut mount.source {
            *fd = crate::filesystem::tree(fd, mount.flags)?.into();
        }
        if path == Path::new("/")
            || self.mounts.len() >= 512
            || self.mounts.insert(path, mount).is_some()
        {
            return Err(bad("conflicting or excessive mounts"));
        }
        Ok(())
    }
    fn oci_mount(&mut self, json: &Json) -> Result<()> {
        let m = Object::new(json, &["destination", "source", "type", "options"])?;
        let path = m.path("destination")?;
        let source = m.opt("source")?.unwrap_or("none");
        let kind = m.opt("type")?.unwrap_or("");
        let mut opt = options(m.strings("options")?)?;
        if kind == "bind" {
            opt.flags.insert(M::BIND);
        }
        if kind == "rbind" {
            opt.flags.insert(M::BIND | M::REC);
        }
        let from = if opt.flags.contains(M::BIND) {
            if !opt.data.as_bytes().is_empty()
                || opt.flags.intersects(
                    M::SYNCHRONOUS | M::DIRSYNC | M::LAZYTIME | M::from_bits_retain(64 | (1 << 23)),
                )
            {
                return Err(bad("unsupported bind options"));
            }
            let p = absolute(Path::new(source))?;
            match pin(&p) {
                Ok(fd) => Source::Bind(fd),
                Err(e) if e.kind() == io::ErrorKind::NotFound && opt.optional => return Ok(()),
                Err(e) => return Err(e),
            }
        } else {
            if opt.remount || kind.is_empty() {
                return Err(bad("mount needs a filesystem or explicit bind"));
            }
            Source::Filesystem {
                name: source.into(),
                kind: if kind == "cgroup" { "cgroup2" } else { kind }.into(),
                data: opt.data,
            }
        };
        self.put(
            path,
            Mount {
                source: from,
                flags: opt.flags,
                propagation: opt.propagation,
                optional: opt.optional,
            },
        )
    }
    fn default_fs(
        &mut self,
        dest: &str,
        kind: &str,
        flags: M,
        data: &str,
        optional: bool,
    ) -> Result<()> {
        if !self.mounts.contains_key(Path::new(dest)) {
            self.put(
                dest.into(),
                Mount {
                    source: Source::Filesystem {
                        name: kind.into(),
                        kind: kind.into(),
                        data: CString::new(data)?,
                    },
                    flags,
                    propagation: Prop::empty(),
                    optional,
                },
            )?;
        }
        Ok(())
    }
    pub fn prepare(
        args: &mut Args,
        bundle_root: Option<File>,
        oci: &[Json],
        linux: Option<Object<'_>>,
        program: &Path,
    ) -> Result<Option<Self>> {
        if !args.ns.new_ns(Kind::Mount) {
            if args.bundle.is_some()
                || args.console
                || args.root.is_some()
                || !oci.is_empty()
                || !args.binds.is_empty()
            {
                return Err(bad("filesystem policy requires a fresh mount namespace"));
            }
            return Ok(None);
        }
        let external = args
            .root
            .as_deref()
            .map(host_directory)
            .transpose()?
            .or(bundle_root)
            .map(|dir| {
                if !dir.metadata()?.is_dir() {
                    return Err(bad("external root needs a directory"));
                }
                // Read-only external trees must already be protected during setup;
                // do not create missing mountpoints on the source as a side effect.
                let flags = if args.readonly || args.overlay.is_some() {
                    M::RDONLY
                } else {
                    M::empty()
                };
                crate::filesystem::tree(&dir, flags).map(File::from)
            })
            .transpose()?;
        let overlay = match args.overlay.take() {
            Some(Overlay::Persistent(p)) => Some(Layer::Persistent(
                crate::filesystem::tree(&host_directory(&p)?, M::empty())?.into(),
            )),
            Some(Overlay::Temporary(size)) => Some(Layer::Temporary(size)),
            None => None,
        };
        let network = args.ns.new_ns(Kind::Net);
        let mut root = Self {
            external,
            terminal: None,
            overlay,
            readonly: args.readonly,
            network,
            userns: args.ns.contains(Kind::User),
            writable_net_sysctl: false,
            propagation: Prop::PRIVATE,
            mounts: BTreeMap::new(),
            readonly_paths: BTreeSet::new(),
            masks: BTreeSet::new(),
            devices: Vec::new(),
        };
        for mount in oci {
            root.oci_mount(mount)?;
        }
        if let Some(linux) = linux {
            if let Some(prop) = linux.opt("rootfsPropagation")? {
                root.propagation = propagation(prop)?;
            }
            for (key, set) in [
                ("readonlyPaths", &mut root.readonly_paths),
                ("maskedPaths", &mut root.masks),
            ] {
                for p in linux.strings(key)? {
                    let path = absolute(Path::new(p))?;
                    if path == Path::new("/") || set.len() >= 512 {
                        return Err(bad("invalid restricted path"));
                    }
                    set.insert(path);
                }
            }
            for json in linux.list("devices")? {
                if root.devices.len() >= 256 {
                    return Err(bad("too many devices"));
                }
                root.devices.push(Device::parse(json)?);
            }
        }
        if root.external.is_none() {
            let path = absolute(program)?;
            args.binds.push(Bind {
                target: path.clone(),
                source: path,
                readonly: true,
                required: true,
            });
            if args.passwd.is_some() || args.group.is_some() {
                for p in ["/etc/passwd", "/etc/group"] {
                    args.binds.push(Bind::same(p, true, true));
                }
            }
        }
        if !network
            && !root.mounts.contains_key(Path::new("/etc/resolv.conf"))
            && !args
                .binds
                .iter()
                .any(|b| b.target == Path::new("/etc/resolv.conf"))
        {
            args.binds.push(Bind::same("/etc/resolv.conf", true, false));
        }
        for (path, b) in resolve(std::mem::take(&mut args.binds))? {
            let flags = if b.readonly { M::RDONLY } else { M::empty() };
            root.put(
                path,
                Mount {
                    source: Source::Bind(b.file),
                    flags,
                    propagation: Prop::empty(),
                    optional: false,
                },
            )?;
        }
        let safe = M::NOEXEC | M::NOSUID;
        root.default_fs(
            "/dev",
            "tmpfs",
            safe | M::NOATIME,
            "size=1M,mode=0755",
            false,
        )?;
        root.default_fs("/dev/shm", "tmpfs", safe | M::NODEV, "mode=1777", false)?;
        root.default_fs(
            "/dev/pts",
            "devpts",
            safe | M::NOATIME,
            if root.userns {
                // In the default one-line UID/GID map, tty GID 5 is not
                // representable. Restrict new terminals to their owner.
                "newinstance,ptmxmode=0666,mode=0600"
            } else {
                "newinstance,ptmxmode=0666,mode=0620,gid=5"
            },
            true,
        )?;
        if args.procfs || args.bundle.is_some() {
            root.default_fs("/proc", "proc", safe | M::NODEV | M::NOATIME, "", false)?;
            if !root.mounts.contains_key(Path::new("/proc/sys"))
                && !root.masks.contains(Path::new("/proc/sys"))
            {
                // Only an implicit default leaves a private netns subtree writable.
                // Neither an explicit /proc nor /proc/sys read-only policy may
                // be undone by this exception.
                let implicit = root.readonly_paths.insert("/proc/sys".into());
                root.writable_net_sysctl =
                    network && implicit && !root.readonly_paths.contains(Path::new("/proc"));
            }
        }
        if args.sysfs || args.bundle.is_some() {
            root.default_fs(
                "/sys",
                "sysfs",
                safe | M::NODEV | M::RELATIME | M::RDONLY,
                "",
                false,
            )?;
        }
        Ok(Some(root))
    }
    pub fn resolver(&mut self, file: File) -> Result<()> {
        self.put(
            "/dev/resolv.conf.d".into(),
            Mount {
                source: Source::Bind(file),
                flags: M::RDONLY | M::NOEXEC | M::NOSUID | M::NODEV | M::NOATIME,
                propagation: Prop::empty(),
                optional: false,
            },
        )
    }
    pub fn console(&mut self, file: File) -> Result<()> {
        self.terminal = Some(file.try_clone()?);
        self.put(
            "/dev/console".into(),
            Mount {
                source: Source::Bind(file),
                flags: M::empty(),
                propagation: Prop::empty(),
                optional: false,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn options_do_not_silently_reset_restrictions() {
        for s in ["bind", "rbind"] {
            let opt = options(vec!["ro", "nodev", "noexec", "nosuid", s, "defaults"]).unwrap();
            assert!(
                opt.flags
                    .contains(M::BIND | M::RDONLY | M::NODEV | M::NOEXEC | M::NOSUID)
            );
        }
        assert!(options(vec!["rshared", "private"]).is_err());
        assert!(options(vec!["size=4k,rw"]).is_err());
        assert!(
            options(vec!["mode=0700", "size=64k"])
                .unwrap()
                .data
                .as_bytes()
                == b"mode=0700,size=64k"
        );
    }
}
