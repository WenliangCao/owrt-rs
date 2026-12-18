//! Discovery is scoped to one invocation. Resolve sysfs identity, pin the
//! device, then classify. A failed read is never equivalent to no device.
use crate::media::{self, Filesystem, Kind, Probe};
use crate::mounts::{Mount, Table, device};
use crate::{DEFAULT, invalid, read, require};
use rustix::fs::{self, Mode, OFlags};
use std::fs::{self as file, File};
use std::io;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt};
use std::path::Path;

pub(crate) struct Config {
    pub name: String,
    pub zstd: bool,
    partitions: Partitions,
}

#[derive(PartialEq, Eq, Debug)]
enum Partitions {
    No,
    Any,
    Siblings(String),
}

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 127
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn number(value: &str) -> io::Result<u32> {
    require(
        value.bytes().all(|c| c.is_ascii_digit()),
        "non-numeric device index",
    )?;
    value.parse().map_err(|_| invalid("invalid device index"))
}

fn field<'a>(input: &'a str, key: &str) -> io::Result<Option<&'a str>> {
    parameter(input.split_ascii_whitespace(), key)
}

// Sysfs uevents are line-oriented. A partition named "rootfs_data copy"
// must not be accepted as "rootfs_data" or inject another parameter.
fn event<'a>(input: &'a str, key: &str) -> io::Result<Option<&'a str>> {
    parameter(input.split_terminator('\n'), key)
}

fn parameter<'a>(tokens: impl Iterator<Item = &'a str>, key: &str) -> io::Result<Option<&'a str>> {
    let mut values = tokens.filter_map(|s| {
        let (k, v) = s.split_once('=')?;
        (key == k).then_some(v)
    });
    let value = values.next();
    require(values.next().is_none(), "conflicting device parameter")?;
    Ok(value)
}

fn parent(root: &str) -> Option<String> {
    let name = root.strip_prefix("/dev/")?;
    if !identifier(name) {
        return None;
    }
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let disk = prefix
        .strip_suffix('p')
        .filter(|s| s.ends_with(|c: char| c.is_ascii_digit()))
        .unwrap_or(prefix);
    (!disk.is_empty()).then(|| disk.to_owned())
}

impl Config {
    pub fn load() -> io::Result<Self> {
        Self::parse(&read("/proc/cmdline", 8192)?)
    }

    fn parse(line: &str) -> io::Result<Self> {
        let name = field(line, "fstools_overlay_name")?.unwrap_or(DEFAULT);
        require(
            identifier(name) && !matches!(name, "rootfs" | "kernel" | "ubi"),
            "invalid overlay name",
        )?;
        let root = field(line, "root")?;
        let partitions = if field(line, "fstools_ignore_partname")? == Some("1") {
            Partitions::No
        } else if let Some(disk) = root.and_then(parent) {
            Partitions::Siblings(disk)
        } else if root.is_none() || field(line, "fstools_partname_fallback_scan")? == Some("1") {
            Partitions::Any
        } else {
            Partitions::No
        };
        Ok(Self {
            name: name.into(),
            zstd: field(line, "fstools_overlay_compression_type")? == Some("zstd"),
            partitions,
        })
    }
}

/// A UBI character device and the block device of its read-only sibling
/// occupy different major/minor namespaces. Do not compare their dev_t.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Ubi {
    controller: u32,
    volume: u32,
}

impl Ubi {
    fn parse(id: &str) -> Option<Self> {
        let (a, b) = id.split_once('_')?;
        Some(Self {
            controller: number(a).ok()?,
            volume: number(b).ok()?,
        })
    }

    fn suffix(self) -> String {
        format!("{}_{}", self.controller, self.volume)
    }

    fn data(self, cfg: &Config, rom: Mount<'_>) -> io::Result<Option<Pinned>> {
        let root = format!("/sys/class/ubi/ubi{}", self.suffix());
        require(
            rom.kind == "squashfs"
                && !rom.writable
                && rom.base == "/"
                && attr(&root, "name")? == "rootfs",
            "expected the read-only rootfs volume",
        )?;
        let pin = ubivolume(&cfg.name, self.controller)?;
        if let Some(Pinned {
            origin: Origin::Ubi(id),
            ..
        }) = &pin
        {
            require(
                self.volume != id.volume,
                "root and data are the same volume",
            )?;
        }
        Ok(pin)
    }
}

fn attr(dir: &str, key: &str) -> io::Result<String> {
    let mut path = std::path::PathBuf::with_capacity(dir.len() + 1 + key.len());
    path.push(dir);
    path.push(key);
    let mut value = read(path, 4096)?;
    if value.ends_with('\n') {
        value.pop();
    }
    require(
        !value.is_empty() && !value.contains('\n'),
        "invalid sysfs attribute",
    )?;
    Ok(value)
}

fn bytes(dir: &str, key: &str) -> io::Result<u64> {
    attr(dir, key)?
        .parse()
        .map_err(|_| invalid("invalid device size"))
}

/// Whether a loop device is bound to this block device at this offset,
/// by the kernel's record of the backing device rather than its path text.
fn backs(fd: &File, disk: u64, offset: u64) -> io::Result<bool> {
    let (major, minor, at) = owrt_platform::fstools::loop_backing(fd)?;
    Ok(major == fs::major(disk) && minor == fs::minor(disk) && at == offset)
}

fn unique<T>(items: &mut Option<T>, value: T) -> io::Result<()> {
    require(items.is_none(), "ambiguous overlay device")?;
    *items = Some(value);
    Ok(())
}

#[derive(Debug)]
enum Origin {
    Ubi(Ubi),
    Part,
    Fit,
    Mtd(u32),
    Loop {
        backing: String,
        disk: u64,
        offset: u64,
    },
}

struct Pinned {
    fd: File,
    origin: Origin,
    path: String,
    sysfs: String,
    sys_inode: u64,
    dev: u64,
}

fn block_open(name: &str, writable: bool) -> io::Result<File> {
    let path = format!("/dev/{name}");
    let flags = if writable {
        OFlags::RDWR
    } else {
        OFlags::RDONLY
    };
    let fd = File::from(fs::open(
        path,
        flags | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )?);
    let st = fd.metadata()?;
    let id = device(&attr(&format!("/sys/class/block/{name}"), "dev")?)?;
    require(
        st.file_type().is_block_device() && st.rdev() == id,
        "wrong block device",
    )?;
    Ok(fd)
}

impl Pinned {
    fn block(name: &str, origin: Origin) -> io::Result<Self> {
        let fd = block_open(name, false)?;
        Self::new(name, format!("/sys/class/block/{name}"), origin, fd)
    }

    fn new(name: &str, sysfs: String, origin: Origin, fd: File) -> io::Result<Self> {
        Ok(Self {
            path: format!("/dev/{name}"),
            sys_inode: file::metadata(&sysfs)?.ino(),
            dev: fd.metadata()?.rdev(),
            sysfs,
            origin,
            fd,
        })
    }

    fn check(&self, label: &str) -> io::Result<()> {
        let meta = file::symlink_metadata(&self.path)?;
        let opened = self.fd.metadata()?;
        require(
            meta.ino() == opened.ino()
                && meta.dev() == opened.dev()
                && meta.rdev() == self.dev
                && self.sys_inode == file::metadata(&self.sysfs)?.ino(),
            "device changed",
        )?;
        match &self.origin {
            Origin::Ubi(id) => {
                let controller = format!("/sys/class/ubi/ubi{}", id.controller);
                require(
                    meta.file_type().is_char_device()
                        && device(&attr(&self.sysfs, "dev")?)? == self.dev
                        && attr(&self.sysfs, "name")? == label
                        && attr(&self.sysfs, "type")? == "dynamic"
                        && attr(&self.sysfs, "corrupted")? == "0"
                        && attr(&self.sysfs, "upd_marker")? == "0"
                        && attr(&controller, "ro_mode")? == "0"
                        && !Path::new(&format!("/sys/class/block/ubiblock{}", id.suffix()))
                            .try_exists()?,
                    "UBI volume is not healthy writable data",
                )?;
            }
            Origin::Part => require(
                event(&read(format!("{}/uevent", self.sysfs), 4096)?, "PARTNAME")? == Some(label),
                "partition name changed",
            )?,
            Origin::Mtd(n) => require(
                attr(&format!("/sys/class/mtd/mtd{n}"), "name")? == label,
                "MTD name changed",
            )?,
            Origin::Loop { disk, offset, .. } => {
                require(backs(&self.fd, *disk, *offset)?, "loop backing changed")?;
            }
            Origin::Fit => {}
        }
        Ok(())
    }

    fn inspect(&self) -> io::Result<Probe> {
        Ok(match self.origin {
            Origin::Ubi(_) => {
                let mut head = [0; 124];
                self.fd.read_exact_at(&mut head, 0)?;
                media::ubi(&head)
            }
            Origin::Mtd(n) => {
                // Allocation can start near the end of a new JFFS2. A
                // blank first eraseblock proves neither absence nor
                // authority to mount an empty device. Skip only all-FF
                // headers; a read error or first unknown marker is final.
                let base = format!("/sys/class/mtd/mtd{n}");
                let size = bytes(&base, "size")?;
                let erase = bytes(&base, "erasesize")?;
                require(
                    (4096..=16_777_216).contains(&erase)
                        && size.is_multiple_of(erase)
                        && (1..=8192).contains(&(size / erase)),
                    "unsupported MTD geometry",
                )?;
                for block in 0..size / erase {
                    let mut head = [0; 12];
                    self.fd.read_exact_at(&mut head, block * erase)?;
                    let probe = media::mtd(head, erase);
                    if probe != Probe::ErasedHeader {
                        return Ok(probe);
                    }
                }
                Probe::ErasedHeader
            }
            _ => {
                let mut head = [0; 1152];
                self.fd.read_exact_at(&mut head, 0)?;
                media::block(&head)
            }
        })
    }
}

fn partitions(cfg: &Config) -> io::Result<Option<Pinned>> {
    let base = match &cfg.partitions {
        Partitions::No => return Ok(None),
        Partitions::Any => "/sys/class/block".into(),
        Partitions::Siblings(name) => format!("/sys/class/block/{name}"),
    };
    let mut found = None;
    let entries = match file::read_dir(base) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    for (i, entry) in entries.enumerate() {
        require(i < 1024, "block discovery limit")?;
        let entry = entry?;
        // A per-disk sysfs directory includes regular attributes (size,
        // queue settings, etc.). They are not partition candidates.
        // /sys/class/block itself, on the other hand, is all symlinks.
        if matches!(cfg.partitions, Partitions::Siblings(_)) && !entry.file_type()?.is_dir() {
            continue;
        }
        if !entry.path().join("partition").try_exists()? {
            continue;
        }
        let uevent = read(entry.path().join("uevent"), 4096)?;
        if event(&uevent, "PARTNAME")? == Some(&cfg.name) {
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| invalid("non-text partition"))?;
            require(identifier(&name), "invalid partition")?;
            unique(&mut found, name)?;
        }
    }
    found.map(|n| Pinned::block(&n, Origin::Part)).transpose()
}

fn ubivolume(label: &str, controller: u32) -> io::Result<Option<Pinned>> {
    let entries = match file::read_dir("/sys/class/ubi") {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        v => v?,
    };
    let mut found = None;
    for (i, entry) in entries.enumerate() {
        require(i < 1024, "UBI discovery limit")?;
        let entry = entry?;
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.strip_prefix("ubi"))
            .and_then(Ubi::parse)
        else {
            continue;
        };
        if id.controller != controller {
            continue;
        }
        let name = format!("ubi{}", id.suffix());
        let dir = format!("/sys/class/ubi/{name}");
        if attr(&dir, "name")? == label {
            unique(&mut found, (name, dir, id))?;
        }
    }
    let Some((name, dir, id)) = found else {
        return Ok(None);
    };
    let fd = File::from(fs::open(
        format!("/dev/{name}"),
        OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )?);
    Ok(Some(Pinned::new(&name, dir, Origin::Ubi(id), fd)?))
}

fn mtd(label: &str) -> io::Result<Option<Pinned>> {
    let list = match read("/proc/mtd", 65536) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    let mut found = None;
    for line in list.lines().skip(1) {
        let Some((fields, name)) = line.split_once('"') else {
            return Err(invalid("bad mtd table"));
        };
        if name.strip_suffix('"') != Some(label) {
            continue;
        }
        let index = fields
            .strip_prefix("mtd")
            .and_then(|s| s.split_once(':'))
            .ok_or_else(|| invalid("bad mtd index"))?
            .0;
        unique(&mut found, number(index)?)?;
    }
    found
        .map(|id| Pinned::block(&format!("mtdblock{id}"), Origin::Mtd(id)))
        .transpose()
}

fn tail(rom: Mount<'_>, activate: bool) -> io::Result<Option<Pinned>> {
    if !matches!(rom.kind, "squashfs" | "erofs") {
        return Ok(None);
    }
    let major = fs::major(rom.dev);
    let minor = fs::minor(rom.dev);
    let disk = format!("/sys/dev/block/{major}:{minor}");
    let uevent = read(format!("{disk}/uevent"), 4096)?;
    let name = event(&uevent, "DEVNAME")?
        .filter(|s| identifier(s))
        .ok_or_else(|| invalid("unidentified root device"))?;
    if name.starts_with("ubiblock") || name.starts_with("mtdblock") {
        return Ok(None);
    }
    let root = block_open(name, false)?;
    require(root.metadata()?.rdev() == rom.dev, "root device changed")?;
    let mut raw = [0; 1152];
    root.read_exact_at(&mut raw, 0)?;
    let size = bytes(&disk, "size")?
        .checked_mul(512)
        .ok_or_else(|| invalid("root size overflow"))?;
    let Some(offset) = media::tail(&raw, rom.kind, size)? else {
        return Ok(None);
    };
    root.read_exact_at(&mut raw, offset)?;
    require(
        matches!(media::block(&raw), Probe::Recognized(_)),
        "unknown or uninitialized tail",
    )?;
    let backing = format!("/dev/{name}");
    for slot in 0..8 {
        let key = format!("loop{slot}");
        if !Path::new(&format!("/sys/class/block/{key}/loop")).try_exists()? {
            continue;
        }
        let fd = block_open(&key, false)?;
        match backs(&fd, rom.dev, offset) {
            Err(e) if e.raw_os_error() == Some(rustix::io::Errno::NXIO.raw_os_error()) => {}
            Err(e) => return Err(e),
            Ok(false) => {}
            Ok(true) => {
                return Ok(Some(Pinned::new(
                    &key,
                    format!("/sys/class/block/{key}"),
                    Origin::Loop {
                        backing,
                        disk: rom.dev,
                        offset,
                    },
                    fd,
                )?));
            }
        }
    }
    require(activate, "tail not active")?;
    let writable = block_open(name, true)?;
    require(writable.metadata()?.rdev() == rom.dev, "wrong loop backing")?;
    for slot in 0..8 {
        let key = format!("loop{slot}");
        let dev = match block_open(&key, true) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            r => r?,
        };
        match owrt_platform::fstools::loop_tail(&dev, &writable, offset) {
            Err(e) if e.kind() == io::ErrorKind::ResourceBusy => continue,
            Err(e) => return Err(e),
            Ok(()) => {
                return Ok(Some(Pinned::new(
                    &key,
                    format!("/sys/class/block/{key}"),
                    Origin::Loop {
                        backing,
                        disk: rom.dev,
                        offset,
                    },
                    dev,
                )?));
            }
        }
    }
    Err(invalid("no free loop device"))
}

fn locate(cfg: &Config, rom: Mount<'_>, activate: bool) -> io::Result<Option<Pinned>> {
    // When booted from a ubiblock only its controller's actual UBI volume
    // can provide this profile's internal data. Never adopt a removable disk
    // with an identically labelled partition instead.
    // The VFS source name may simply be "/dev/root". Resolve the real
    // kernel identity, not that display name or a boot-loader hint.
    let lower = format!(
        "/sys/dev/block/{}:{}",
        fs::major(rom.dev),
        fs::minor(rom.dev)
    );
    let uevent = read(format!("{lower}/uevent"), 4096)?;
    let name = event(&uevent, "DEVNAME")?
        .filter(|s| identifier(s))
        .ok_or_else(|| invalid("unidentified root device"))?;
    if let Some(suffix) = name.strip_prefix("ubiblock") {
        return Ubi::parse(suffix)
            .ok_or_else(|| invalid("invalid UBI root"))?
            .data(cfg, rom);
    }
    if name.starts_with("mtdblock") {
        return mtd(&cfg.name);
    }
    if name == "fit0" && cfg.name == DEFAULT && Path::new("/dev/fitrw").try_exists()? {
        return Ok(Some(Pinned::block("fitrw", Origin::Fit)?));
    }
    if let Some(p) = partitions(cfg)? {
        let boot = file::canonicalize(lower)?;
        let data = file::canonicalize(&p.sysfs)?;
        require(
            boot.parent().is_some() && boot.parent() == data.parent(),
            "data partition is not a sibling of the boot partition",
        )?;
        return Ok(Some(p));
    }
    if cfg.name == DEFAULT {
        tail(rom, activate)
    } else {
        Ok(None)
    }
}

/// Only these values can be mounted: a positively recognized filesystem
/// or a first boot on a fully unmapped UBI volume of our own boot disk.
pub(crate) struct Volume {
    pin: Pinned,
    label: String,
    existing: Option<Filesystem>,
}

impl Volume {
    pub fn find(table: &Table<'_>, cfg: &Config, start: bool) -> io::Result<Option<Self>> {
        let rom = table.lower()?;
        let Some(pin) = locate(cfg, rom, start)? else {
            return Ok(None);
        };
        pin.check(&cfg.name)?;
        if !matches!(pin.origin, Origin::Ubi(_)) {
            require(pin.dev != rom.dev, "root and data are the same device")?;
        }
        let existing = match pin.inspect()? {
            Probe::Recognized(fs) => Some(fs),
            Probe::ErasedHeader
                if start && cfg.name == DEFAULT && matches!(pin.origin, Origin::Ubi(_)) =>
            {
                let count = bytes(&pin.sysfs, "reserved_ebs")?;
                let leb = bytes(&pin.sysfs, "usable_eb_size")?;
                require(
                    (1..=8192).contains(&count)
                        && leb > 0
                        && count.checked_mul(leb) == Some(bytes(&pin.sysfs, "data_bytes")?)
                        && owrt_platform::fstools::ubi_unmapped(&pin.fd, count as i32)?,
                    "incomplete UBI image",
                )?;
                None
            }
            Probe::Snapshot => return Err(invalid("snapshot requires the legacy boot image")),
            Probe::Upgrade => return Err(invalid("raw upgrade payload requires manual recovery")),
            Probe::LegacyMark => return Err(invalid("unverified old reset marker")),
            _ => return Err(invalid("unknown or uninitialized data volume")),
        };
        Ok(Some(Self {
            pin,
            label: cfg.name.clone(),
            existing,
        }))
    }

    pub fn needs_initialization(&self) -> bool {
        self.existing.is_none()
    }

    pub fn kind(&self) -> Kind {
        self.existing.map_or(Kind::Ubifs, |fs| fs.kind)
    }

    pub fn path(&self) -> &str {
        &self.pin.path
    }

    pub fn matches(&self, mount: Mount<'_>) -> bool {
        if mount.kind != self.kind().name() || mount.source != self.path() {
            return false;
        }
        match self.pin.origin {
            Origin::Ubi(id) => {
                mount.option("ubi").and_then(|n| number(n).ok()) == Some(id.controller)
                    && mount.option("vol").and_then(|n| number(n).ok()) == Some(id.volume)
            }
            _ => mount.dev == self.pin.dev,
        }
    }

    pub fn ensure_unmounted(&self, table: &Table<'_>) -> io::Result<()> {
        require(
            !table.any(|m| {
                m.source == self.path()
                    || match self.pin.origin {
                        Origin::Ubi(id) => {
                            m.kind == "ubifs"
                                && m.option("ubi").and_then(|v| number(v).ok())
                                    == Some(id.controller)
                                && m.option("vol").and_then(|v| number(v).ok()) == Some(id.volume)
                        }
                        _ => m.dev == self.pin.dev,
                    }
            }),
            "data already in use",
        )?;
        self.pin.check(&self.label)
    }

    /// The binding survives reboot but not volume replacement. Do not bind
    /// to UBI's dynamically assigned character-device major or a loop slot.
    pub fn binding(&self) -> io::Result<String> {
        require(self.label == DEFAULT, "only rootfs_data can be reset")?;
        let fs = self
            .existing
            .ok_or_else(|| invalid("uninitialized volume"))?;
        let id = fs.uuid.ok_or_else(|| invalid("no stable reset identity"))?;
        self.pin.check(&self.label)?;
        require(
            self.pin.inspect()? == Probe::Recognized(fs),
            "filesystem changed",
        )?;
        let disk = match &self.pin.origin {
            Origin::Loop {
                backing, offset, ..
            } => format!("{backing}:{offset}"),
            _ => self.path().to_owned(),
        };
        Ok(format!("{}:{}:{id:032x}", fs.kind.name(), disk))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_partition_search_and_reject_untrusted_names() -> io::Result<()> {
        for (root, disk) in [
            ("/dev/mmcblk0p2", "mmcblk0"),
            ("/dev/sda2", "sda"),
            ("/dev/nvme0n1p3", "nvme0n1"),
            ("/dev/vda1", "vda"),
        ] {
            assert_eq!(
                Config::parse(&format!("root={root}"))?.partitions,
                Partitions::Siblings(disk.into())
            );
        }
        assert_eq!(
            Config::parse("root=PARTUUID=foo")?.partitions,
            Partitions::No
        );
        assert_eq!(
            Config::parse("root=PARTUUID=foo fstools_partname_fallback_scan=1")?.partitions,
            Partitions::Any
        );
        assert_eq!(
            Config::parse("fstools_ignore_partname=1")?.partitions,
            Partitions::No
        );
        assert!(Config::parse("fstools_overlay_name=rootfs").is_err());
        assert!(Config::parse("fstools_overlay_name=../data").is_err());
        assert!(Config::parse("root=A root=B").is_err());
        assert_eq!(Config::parse("rootx=A root=B")?.name, DEFAULT);
        Ok(())
    }
    #[test]
    fn sysfs_fields_are_not_shell_words() -> io::Result<()> {
        let uevent = "DEVNAME=vda2\nPARTNAME=rootfs_data copy DEVNAME=vda1\n";
        assert_eq!(event(uevent, "DEVNAME")?, Some("vda2"));
        assert_ne!(event(uevent, "PARTNAME")?, Some(DEFAULT));
        assert_eq!(event("PARTNAME=rootfs_data\n", "PARTNAME")?, Some(DEFAULT));
        assert!(event("PARTNAME=x\nPARTNAME=rootfs_data\n", "PARTNAME").is_err());
        Ok(())
    }

    #[test]
    fn no_prefix_or_suffix_slop_in_ubi_names() {
        for (a, b) in [(0, 1), (255, 2), (2, 123)] {
            let id = Ubi {
                controller: a,
                volume: b,
            };
            assert_eq!(Ubi::parse(&id.suffix()), Some(id));
        }
        for bad in [
            "_",
            "1_",
            "2_1x",
            "_0",
            "0_+1",
            "-1_0",
            "1_2_3",
            "0_4294967296",
        ] {
            assert!(Ubi::parse(bad).is_none());
        }
    }
}
