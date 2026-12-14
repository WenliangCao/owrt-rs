//! Use one bounded mountinfo snapshot per decision. Never infer mount status
//! from a path existing, the helper's exit status, or a substring match.
use crate::{OVERLAY, RAM, invalid, read_reserved, require};
use rustix::fs::{self, AtFlags, StatxFlags};
use std::fs::File;
use std::io;

pub(crate) fn device(value: &str) -> io::Result<u64> {
    let bad = || invalid("invalid mount device");
    let (a, b) = value.split_once(':').ok_or_else(bad)?;
    let parse = |s: &str| {
        require(s.bytes().all(|c| c.is_ascii_digit()), "bad device number")?;
        s.parse::<u32>().map_err(|_| bad())
    };
    Ok(fs::makedev(parse(a)?, parse(b)?))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Mount<'a> {
    pub id: u64,
    pub dev: u64,
    pub base: &'a str,
    pub target: &'a str,
    pub kind: &'a str,
    pub source: &'a str,
    pub writable: bool,
    pub shared: bool,
    options: &'a str,
}

fn contains(list: &str, item: &str) -> bool {
    list.split(',').any(|s| s == item)
}

impl<'a> Mount<'a> {
    fn parse(line: &'a str) -> io::Result<Self> {
        let bad = || invalid("malformed mountinfo");
        let (left, right) = line.split_once(" - ").ok_or_else(bad)?;
        let mut fields = left.split_ascii_whitespace();
        let id = fields.next().ok_or_else(bad)?.parse().map_err(|_| bad())?;
        let _parent: u64 = fields.next().ok_or_else(bad)?.parse().map_err(|_| bad())?;
        let dev = device(fields.next().ok_or_else(bad)?)?;
        let base = fields.next().ok_or_else(bad)?;
        let target = fields.next().ok_or_else(bad)?;
        let flags = fields.next().ok_or_else(bad)?;
        require(
            base.starts_with('/') && target.starts_with('/'),
            "relative mountinfo path",
        )?;
        let mut suffix = right.split_ascii_whitespace();
        let kind = suffix.next().ok_or_else(bad)?;
        let source = suffix.next().ok_or_else(bad)?;
        let options = suffix.next().ok_or_else(bad)?;
        require(suffix.next().is_none(), "trailing mountinfo")?;
        let writable = [flags, options]
            .iter()
            .all(|s| contains(s, "rw") && !contains(s, "ro"));
        Ok(Self {
            id,
            dev,
            base,
            target,
            kind,
            source,
            writable,
            shared: fields.any(|f| f.starts_with("shared:")),
            options,
        })
    }

    pub fn option(&self, name: &str) -> Option<&str> {
        self.options.split(',').find_map(|s| {
            let (key, value) = s.split_once('=')?;
            (key == name).then_some(value)
        })
    }

    fn overlay(self, root: &str) -> bool {
        self.kind == "overlay"
            && self.base == "/"
            && self.source.strip_prefix("overlayfs:") == Some(root)
            && self.writable
            && self
                .option("upperdir")
                .and_then(|p| p.strip_suffix("/upper"))
                == Some(root)
            && self.option("workdir").and_then(|p| p.strip_suffix("/work")) == Some(root)
            && self.option("lowerdir") == Some("/")
    }

    /// Check the *opened mount*, not just its pathname. Bind mounts sharing
    /// st_dev can otherwise look like an unrelated directory on the same fs.
    pub fn check_fd(self, fd: &File) -> io::Result<()> {
        let s = fs::statx(fd, "", AtFlags::EMPTY_PATH, StatxFlags::MNT_ID)?;
        require(
            s.stx_mask & StatxFlags::MNT_ID.bits() != 0 && s.stx_mnt_id == self.id,
            "mount changed before use",
        )
    }
}

pub(crate) struct Snapshot(String);

impl Snapshot {
    pub fn capture() -> io::Result<Self> {
        // This is a starting capacity, never a truncation boundary.
        Ok(Self(read_reserved(
            "/proc/self/mountinfo",
            256 * 1024,
            1024,
        )?))
    }

    pub fn table(&self) -> io::Result<Table<'_>> {
        require(self.0.ends_with('\n'), "truncated mountinfo")?;
        let count = self.0.lines().take(1025).count();
        require(count <= 1024, "mount limit exceeded")?;
        let mut rows = Vec::with_capacity(count);
        for line in self.0.lines() {
            rows.push(Mount::parse(line)?);
        }
        let table = Table(rows);
        table.get("/")?;
        Ok(table)
    }
}

#[derive(Debug)]
pub(crate) struct Table<'a>(Vec<Mount<'a>>);

impl<'a> Table<'a> {
    pub fn find(&self, path: &str) -> io::Result<Option<Mount<'a>>> {
        let mut it = self.0.iter().filter(|m| m.target == path);
        let first = it.next().copied();
        require(it.next().is_none(), "ambiguous stacked mounts")?;
        Ok(first)
    }

    pub fn get(&self, path: &str) -> io::Result<Mount<'a>> {
        self.find(path)?
            .ok_or_else(|| invalid("required mount absent"))
    }

    pub fn any(&self, test: impl FnMut(&Mount<'_>) -> bool) -> bool {
        self.0.iter().any(test)
    }

    pub fn active(&self) -> io::Result<Option<&'static str>> {
        let root = self.get("/")?;
        Ok([OVERLAY, RAM].into_iter().find(|p| root.overlay(p)))
    }

    pub fn lower(&self) -> io::Result<Mount<'a>> {
        if self.get("/")?.kind == "overlay" {
            self.get("/rom")
        } else {
            self.get("/")
        }
    }

    /// A mounted filesystem is eligible for a reset only if its root and
    /// contents are not also reachable as separate mounts in this namespace.
    pub fn exclusive(&self, m: Mount<'_>) -> io::Result<()> {
        require(
            m.writable && !m.shared && m.base == "/",
            "not a private writable volume",
        )?;
        require(
            !self.any(|other| {
                other.id != m.id
                    && (other.dev == m.dev
                        || other
                            .target
                            .strip_prefix(m.target)
                            .is_some_and(|tail| tail.starts_with('/')))
            }),
            "volume has a child or alias mount",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ROOT: &str = "34 1 0:28 / / rw,noatime - overlay overlayfs:/overlay rw,lowerdir=/,upperdir=/overlay/upper,workdir=/overlay/work\n";
    const DATA: &str =
        "31 34 0:27 / /overlay rw,noatime - ubifs /dev/ubi0_1 rw,assert=read-only,ubi=0,vol=1\n";

    #[test]
    fn exact_mount_and_superblock_flags() -> io::Result<()> {
        let snapshot = Snapshot(format!("{ROOT}{DATA}"));
        let t = snapshot.table()?;
        assert_eq!(t.active()?, Some(OVERLAY));
        t.exclusive(t.get(OVERLAY)?)?;
        for change in [
            "upperdir=/overlay2/upper",
            "upperdir=/overlay/upper0",
            "index=off",
        ] {
            let s = Snapshot(ROOT.replace("upperdir=/overlay/upper", change));
            assert_eq!(s.table()?.active()?, None);
        }
        for change in [
            DATA.replace("rw,noatime", "ro,noatime"),
            DATA.replace("rw,assert", "ro,assert"),
            DATA.replace(" - ", " shared:9 - "),
            DATA.replace(" / /overlay", " /upper /overlay"),
        ] {
            let s = Snapshot(format!("{ROOT}{change}"));
            let t = s.table()?;
            assert!(t.exclusive(t.get(OVERLAY)?).is_err());
        }
        Ok(())
    }

    #[test]
    fn fuzz_mount_identity_and_topology() {
        // Deterministic grammar-based mutations: the oracle is defined by
        // how we built the row, not by reparsing it with the production code.
        let mut seed = 0x9e37_79b9u32;
        for _ in 0..4096 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let position = (seed as usize) % 18;
            let mut field = String::from("/overlay/upper");
            field.insert(
                position.min(field.len()),
                char::from(b'a' + (seed % 26) as u8),
            );
            let bad_root = Snapshot(ROOT.replace("/overlay/upper", &field));
            assert_eq!(
                bad_root.table().expect("well formed").active().unwrap(),
                None
            );

            let alias = seed & 1 != 0;
            let child = seed & 2 != 0;
            let target = if child { "/overlay" } else { "/overlay2" };
            let dev = if alias { "0:27" } else { "0:3" };
            let extra = format!("77 31 {dev} / {target}/dir\\040{seed} rw - tmpfs tmpfs rw\n");
            let s = Snapshot(format!("{ROOT}{DATA}{extra}"));
            let t = s.table().expect("generated valid input");
            assert_eq!(
                t.exclusive(t.get(OVERLAY).expect("volume")).is_ok(),
                !alias && !child
            );
        }
    }

    #[test]
    fn no_stacks_aliases_or_truncated_snapshots() -> io::Result<()> {
        for extra in [
            "77 31 0:3 / /overlay/x rw - tmpfs tmpfs rw\n",
            "77 31 0:27 /upper /x rw - ubifs /dev/ubi0_1 rw\n",
        ] {
            let s = Snapshot(format!("{ROOT}{DATA}{extra}"));
            let t = s.table()?;
            assert!(t.exclusive(t.get(OVERLAY)?).is_err());
        }
        for s in [
            ROOT.trim_end().to_owned(),
            ROOT.repeat(2),
            ROOT.replace("0:28", "-1:2"),
            ROOT.replace("0:28", "1:4294967296"),
            ROOT.replace(" - ", " "),
        ] {
            assert!(Snapshot(s).table().is_err());
        }
        Ok(())
    }
}
