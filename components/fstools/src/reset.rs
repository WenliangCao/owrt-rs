//! Only explicit confirmation can publish a reset request. Only an offline,
//! independently identified backing filesystem can consume it. In particular
//! neither a failed mount nor a missing/pending .fs_state grants this power.
use crate::discover::{Config, Volume};
use crate::mounts::{Snapshot, Table};
use crate::tree::{self, Tree};
use crate::{Entry, OVERLAY, STAGE, boot, invalid, log, require};
use rustix::fs::{self, AtFlags, Dir, FileType};
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};

const REQUEST: &str = ".owrt-reset-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Retain {
    None,
    Upgrade,
}

impl Retain {
    fn record(self, binding: &str) -> String {
        let op = match self {
            Self::None => "discard-all",
            Self::Upgrade => "preserve-upgrade",
        };
        format!("owrt-reset-v1:{op}:{binding}")
    }

    fn decode(bytes: &[u8], binding: &str) -> io::Result<Self> {
        [Self::None, Self::Upgrade]
            .into_iter()
            .find(|policy| policy.record(binding).as_bytes() == bytes)
            .ok_or_else(|| invalid("invalid reset request or replacement volume"))
    }
}

#[derive(Debug)]
pub(crate) struct Intent {
    retain: Retain,
    reboot: bool,
    mark: bool,
}

// Like the native CGI path, consume only the input we actually need.
// Never construct std's 8 KiB stdin buffer, even for an interactive reset.
// A -y command should not touch stdin at all.
pub(crate) struct Answer;

impl Read for Answer {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        Ok(rustix::io::read(rustix::stdio::stdin(), buf)?)
    }
}

fn ask(mut input: impl Read) -> io::Result<()> {
    let mut answer = [0];
    input.read_exact(&mut answer)?;
    require(answer == *b"y", "cancelled")
}

impl Intent {
    pub fn confirm(entry: Entry, args: &[&[u8]], input: impl Read) -> io::Result<Self> {
        let mut yes = false;
        let mut reboot = false;
        let mut retain = Retain::None;
        for (i, arg) in args.iter().enumerate() {
            if *arg == b"--" && i + 1 == args.len() {
                break;
            }
            let flags = arg
                .strip_prefix(b"-")
                .filter(|s| !s.is_empty())
                .ok_or_else(|| invalid("invalid factoryreset arguments"))?;
            for flag in flags {
                match flag {
                    b'y' => yes = true,
                    b'r' => reboot = true,
                    b'k' => retain = Retain::Upgrade,
                    _ => return Err(invalid("unknown factoryreset option")),
                }
            }
        }
        let mark = entry == Entry::Mark;
        require(!mark || !reboot, "jffs2mark does not reboot")?;
        if !yes {
            log(format_args!(
                "This will erase all settings and remove any installed packages. Are you sure? [N/y]"
            ));
            ask(input)?;
        }
        Ok(Self {
            retain,
            reboot,
            mark,
        })
    }
}

pub(crate) fn requested(root: &Tree) -> io::Result<bool> {
    Ok(tree::stat(&root.0, REQUEST)?.is_some())
}

fn publish(root: &Tree, volume: &Volume, policy: Retain) -> io::Result<()> {
    root.initialized()?;
    if policy == Retain::Upgrade {
        root.check_upgrade()?;
    }
    let binding = volume.binding()?;
    let encoded = policy.record(&binding);
    match tree::control(&root.0, REQUEST)? {
        Some(prior) => require(prior == encoded.as_bytes(), "another reset request exists")?,
        None => fs::symlinkat(encoded.as_str(), &root.0, REQUEST)?,
    }
    root.0.sync_all()?;
    fs::syncfs(&root.0)?;
    require(
        tree::control(&root.0, REQUEST)?.as_deref() == Some(encoded.as_bytes()),
        "reset request not committed",
    )?;
    log(format_args!(
        "factory reset scheduled for next native preinit; reboot required"
    ));
    Ok(())
}

pub(crate) fn authorize(intent: Intent) -> io::Result<()> {
    let cfg = Config::load()?;
    let snapshot = Snapshot::capture()?;
    let table = snapshot.table()?;
    let volume = Volume::find(&table, &cfg, false)?.ok_or_else(|| invalid("no reset volume"))?;
    if let Some(point) = table.find(OVERLAY)? {
        require(
            !intent.mark && table.active()? == Some(OVERLAY) && volume.matches(point),
            "not the active internal root overlay",
        )?;
        table.exclusive(point)?;
        publish(&Tree::open(point)?, &volume, intent.retain)?;
    } else {
        require(
            table.get("/")?.kind == "squashfs" && table.active()?.is_none(),
            "offline reset requires the original root",
        )?;
        boot::require_overlay()?;
        volume.ensure_unmounted(&table)?;
        volume.binding()?;
        let mut stage = boot::stage(&volume, &cfg)?;
        {
            let view = Snapshot::capture()?;
            let mounts = view.table()?;
            let tree = offline(&mounts, &volume)?;
            publish(&tree, &volume, intent.retain)?;
        }
        stage.release()?;
    }
    if intent.reboot {
        fs::sync();
        std::thread::sleep(std::time::Duration::from_secs(2));
        rustix::system::reboot(rustix::system::RebootCommand::Restart)?;
    }
    Ok(())
}

/// Only the mount made at this preinit's fixed staging point can reach the
/// offline sweep. A mounted upper, other holder or nested mount vetoes it.
fn offline(table: &Table<'_>, volume: &Volume) -> io::Result<Tree> {
    let point = table.get(STAGE)?;
    require(
        volume.matches(point) && !table.any(|m| m.kind == "overlay"),
        "not an offline internal filesystem",
    )?;
    table.exclusive(point)?;
    Tree::open(point)
}

/// Reset never traverses an active overlay or a caller-provided path.
/// Keep the durable request until every other selected name has gone
/// and all associated filesystem operations have completed.
pub(crate) fn consume(table: &Table<'_>, volume: &Volume) -> io::Result<()> {
    let root = offline(table, volume)?;
    let Some(record) = tree::control(&root.0, REQUEST)? else {
        return Ok(());
    };
    let binding = volume.binding()?;
    let permit = Retain::decode(&record, &binding)?;
    boot::require_overlay()?;
    let sweep = Sweep { root, permit };
    sweep.walk(Pass::Inspect)?;
    if permit == Retain::Upgrade {
        sweep.root.preserve_upgrade()?;
    }
    require(volume.binding()? == binding, "reset device changed")?;
    sweep.walk(Pass::Erase)?;
    sweep.walk(Pass::Verify)?;
    fs::syncfs(&sweep.root.0)?;
    require(
        tree::control(&sweep.root.0, REQUEST)?.as_deref() == Some(record.as_slice()),
        "reset request changed",
    )?;
    fs::unlinkat(&sweep.root.0, REQUEST, AtFlags::empty())?;
    sweep.root.0.sync_all()?;
    fs::syncfs(&sweep.root.0)?;
    Ok(())
}

struct Sweep {
    root: Tree,
    permit: Retain,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Inspect,
    Erase,
    Verify,
}

struct Level {
    dir: File,
    entries: Dir,
    name: CString,
}

impl Level {
    fn open(dir: File, name: CString) -> io::Result<Self> {
        Ok(Self {
            entries: Dir::read_from(&dir)?,
            dir,
            name,
        })
    }
}

impl Sweep {
    fn walk(&self, pass: Pass) -> io::Result<()> {
        // Iterative, no pathname concatenation, d_type assumptions, symlink
        // traversal, glob omissions or depth-dependent call-stack usage.
        let mut stack = vec![Level::open(self.root.0.try_clone()?, CString::default())?];
        let mut remaining = 262_144u32;
        while let Some(level) = stack.last_mut() {
            let Some(entry) = level.entries.next() else {
                let completed = stack.pop().ok_or_else(|| invalid("empty traversal"))?;
                if let Some(parent) = stack.last()
                    && pass == Pass::Erase
                {
                    fs::unlinkat(&parent.dir, completed.name.as_c_str(), AtFlags::REMOVEDIR)?;
                }
                continue;
            };
            let entry = entry?;
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            if level.name.is_empty()
                && (name.to_bytes() == REQUEST.as_bytes()
                    || (self.permit == Retain::Upgrade && name.to_bytes() == b"sysupgrade.tgz"))
            {
                continue;
            }
            require(pass != Pass::Verify, "reset left unremoved entries")?;
            remaining = remaining
                .checked_sub(1)
                .ok_or_else(|| invalid("reset entry limit exceeded"))?;
            let meta = fs::statat(&level.dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
            if FileType::from_raw_mode(meta.st_mode) == FileType::Directory {
                let child = tree::dir(&level.dir, name)?;
                require(stack.len() < 96, "reset depth limit exceeded")?;
                stack.push(Level::open(child, name.to_owned())?);
            } else if pass == Pass::Erase {
                fs::unlinkat(&level.dir, name, AtFlags::empty())?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_authorization() {
        for b in 0..=255 {
            assert_eq!(ask([b].as_slice()).is_ok(), b == b'y');
        }
        for args in [
            b"-Y".as_slice(),
            b"-ny",
            b"--yes",
            b"-y!",
            b"/dev/ubi0_1",
            b"-",
        ] {
            assert!(Intent::confirm(Entry::Reset, &[args], b"y".as_slice()).is_err());
        }
        assert!(Intent::confirm(Entry::Mark, &[b"-yr"], io::empty()).is_err());
        let approved = Intent::confirm(Entry::Alias, &[b"-ky", b"-r"], io::empty()).expect("valid");
        assert!(approved.reboot && approved.retain == Retain::Upgrade && !approved.mark);
    }

    #[test]
    fn truncated_or_rebound_records_are_never_permits() {
        let a = "ubifs:/dev/ubi0_1:00000000000000000000000000000001";
        let b = "ubifs:/dev/ubi0_1:00000000000000000000000000000002";
        for policy in [Retain::None, Retain::Upgrade] {
            let record = policy.record(a).into_bytes();
            assert!(Retain::decode(&record, b).is_err());
            assert_eq!(Retain::decode(&record, a).expect("authorized"), policy);
            for len in 0..record.len() {
                assert!(Retain::decode(&record[..len], a).is_err());
                for bit in 0..8 {
                    let mut changed = record.clone();
                    changed[len] ^= 1 << bit;
                    assert!(Retain::decode(&changed, a).is_err());
                }
            }
        }
    }
}
