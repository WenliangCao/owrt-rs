//! Narrow upgrade of a deprecated option. Do not commit a user's
//! pending changes, reserialize unrelated text, or replace prior evidence.
use super::{NAME, keys};
use owrt_uci::{Context, OptionValue, Section, sys};
use rustix::fs::{CWD, FlockOperation, RenameFlags, flock, renameat_with};
use std::{
    fs::{self, File},
    io::{self, Error, ErrorKind, Read, Write},
    os::unix::fs::MetadataExt,
    path::Path,
};

const CONFIG: &str = "/etc/config/dropbear";
const BACKUP: &str = "/etc/config/dropbear.before-upgrade";

pub(super) fn parse(mut text: &[u8]) -> Option<Vec<Section>> {
    let mut ctx = Context::new();
    let i = owrt_uci::parse::import(&mut ctx, &mut text, Some(NAME), None, true).ok()??;
    (ctx.root.len() == 1).then(|| ctx.root.remove(i).sections)
}

fn plan(text: &str, current: &[Section]) -> Option<String> {
    let mut expected = parse(text.as_bytes())?;
    if expected != current || text.contains('\0') {
        return None;
    }
    let mut count = 0;
    for section in &mut expected {
        let Some(i) = section.find_option("rsakeyfile") else {
            continue;
        };
        if section.ty != NAME || section.find_option("keyfile").is_some() {
            return None;
        }
        let opt = &mut section.options[i];
        let OptionValue::Str(value) = &opt.value else {
            return None;
        };
        if value.is_empty() {
            return None;
        }
        opt.value = OptionValue::List(vec![value.clone()]);
        opt.name = "keyfile".into();
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let mut next = String::with_capacity(text.len());
    let mut changed = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_start_matches([' ', '\t']);
        if let Some(rest) = body.strip_prefix("option")
            && rest.starts_with([' ', '\t'])
            && let Some(tail) = rest
                .trim_start_matches([' ', '\t'])
                .strip_prefix("rsakeyfile")
            && tail.starts_with([' ', '\t'])
        {
            next.push_str(&line[..line.len() - body.len()]);
            next.push_str("list keyfile");
            next.push_str(tail);
            changed += 1;
        } else {
            next.push_str(line);
        }
    }
    // In particular don't substitute a literal embedded in a multiline
    // command; the parsed result must have just the intended type change.
    (count == changed && parse(next.as_bytes())? == expected).then_some(next)
}

fn absent(path: &str) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

fn unchanged(fd: &File) -> io::Result<bool> {
    if !absent("/tmp/.uci/dropbear") || !absent("/var/run/uci/dropbear") {
        return Ok(false);
    }
    let Some(current) = keys::file(Path::new(CONFIG))? else {
        return Ok(false);
    };
    let old = fd.metadata()?;
    let now = current.metadata()?;
    Ok(old.dev() == now.dev() && old.ino() == now.ino() && now.mode() & 0o022 == 0)
}

fn publish(dest: &str, text: &str, flags: RenameFlags) -> io::Result<()> {
    let (mut tmp, path) = sys::mkstemp("/etc/config/.owrt-dropbear-XXXXXX")?;
    let result = (|| -> io::Result<()> {
        tmp.write_all(text.as_bytes())?;
        tmp.sync_all()?;
        renameat_with(CWD, path.as_str(), CWD, dest, flags)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&path);
    }
    result
}

pub(super) fn upgrade(sections: &[Section]) -> io::Result<bool> {
    if !absent(BACKUP) {
        return Ok(false);
    }
    let Some(fd) = keys::file(Path::new(CONFIG))? else {
        return Ok(false);
    };
    flock(&fd, FlockOperation::NonBlockingLockExclusive)?;
    if !unchanged(&fd)? {
        return Ok(false);
    }
    // The optional rewrite must not allocate more input than the ubus
    // request ceiling. An oversized file is still usable without migration.
    let limit = owrt_ubus::msg::MAX_MSGLEN;
    let mut original = String::new();
    (&fd).take(limit as u64 + 1).read_to_string(&mut original)?;
    if original.len() > limit {
        return Ok(false);
    }
    let Some(next) = plan(&original, sections) else {
        return Ok(false);
    };
    let dir = File::open("/etc/config")?;
    publish(BACKUP, &original, RenameFlags::NOREPLACE)?;
    dir.sync_all()?;
    if !unchanged(&fd)? {
        return Err(Error::other("configuration changed during migration"));
    }
    publish(CONFIG, &next, RenameFlags::empty())?;
    dir.sync_all()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_only_the_matching_option_and_is_idempotent() {
        let old = "# option rsakeyfile 'keep'\nconfig dropbear 'old'\n\toption  rsakeyfile  'K' # keep\n option rsakeyfile2 'unchanged'\n";
        let current = parse(old.as_bytes()).unwrap();
        let next = plan(old, &current).unwrap();
        assert_eq!(next, old.replace("option  rsakeyfile  ", "list keyfile  "));
        assert!(plan(&next, &parse(next.as_bytes()).unwrap()).is_none());
        assert!(plan(old, &[]).is_none());
    }
    #[test]
    fn rejects_conflicting_lists_literals_and_non_dropbear_sections() {
        for old in [
            "config dropbear\n list keyfile 'one'\n option rsakeyfile 'two'\n",
            "config other\n option rsakeyfile 'three'\n",
            "config dropbear\n option 'rsakeyfile' 'four'\n",
            "config dropbear\n option ForceCommand 'first\noption rsakeyfile fake\nlast'\n option rsakeyfile 'real'\n",
        ] {
            let current = parse(old.as_bytes()).unwrap();
            assert!(plan(old, &current).is_none());
        }
    }
}
