//! Byte-preserving image and configuration I/O. Only scan the flat
//! module directories of this kernel; no depmod database is required.
use super::{regular, system, Budget, Log, LIMIT};
use std::collections::BTreeMap;
use std::ffi::{CString, OsStr};
use std::io::{self, ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const MAX_PATHS: usize = 4096;
const MAX_FILES: usize = 4096;

pub(super) fn read(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let (file, snapshot) = regular(path)?;
    let len = snapshot.size;
    if len > max {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let mut result = Vec::new();
    result
        .try_reserve_exact(len)
        .map_err(|_| ErrorKind::OutOfMemory)?;
    // procfs can report a zero length even for a non-empty snapshot.
    file.take(max as u64 + 1).read_to_end(&mut result)?;
    if result.len() > max {
        return Err(ErrorKind::FileTooLarge.into());
    }
    Ok(result)
}

pub(super) fn directories(log: &Log) -> io::Result<Vec<PathBuf>> {
    let release = system::release();
    let mut dirs = Vec::new();
    for root in system::roots() {
        let path = root.join("modules").join(&release);
        if path.is_dir() {
            if dirs.len() >= 128 {
                return Err(ErrorKind::FileTooLarge.into());
            }
            dirs.push(path);
        }
    }
    if dirs.is_empty() {
        log.error(&[
            b"no module folders for kernel version ",
            release.as_bytes(),
            b" found",
        ]);
        return Err(ErrorKind::NotFound.into());
    }
    Ok(dirs)
}

pub(super) fn resolve(dirs: &[PathBuf], arg: &[u8]) -> Option<PathBuf> {
    let path = Path::new(OsStr::from_bytes(arg));
    if path.is_file() {
        return Some(path.to_owned());
    }
    // A name, not a second attempt to interpret an absolute path.
    if path.is_absolute() {
        return None;
    }
    let mut with_suffix = path.as_os_str().to_os_string();
    with_suffix.push(".ko");
    dirs.iter()
        .map(|dir| dir.join(&with_suffix))
        .find(|p| p.is_file())
}

fn add(paths: &mut Vec<PathBuf>, path: PathBuf, budget: &mut Budget) -> io::Result<()> {
    if paths.len() >= MAX_PATHS {
        return Err(ErrorKind::FileTooLarge.into());
    }
    budget.take(path.as_os_str().len())?;
    paths.push(path);
    Ok(())
}

pub(super) fn modules(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    let mut budget = Budget::default();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path
            .file_name()
            .is_some_and(|p| !p.as_bytes().starts_with(b".") && p.as_bytes().ends_with(b".ko"))
        {
            add(&mut paths, path, &mut budget)?;
        }
    }
    paths.sort_unstable_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    Ok(paths)
}

/// The loader appends '*' directly, including to a prefix without a
/// slash. Match GLOB_NOESCAPE and C-locale ordering, not shell expansion.
pub(super) fn manifests(pattern: &[u8]) -> io::Result<Vec<PathBuf>> {
    if pattern.len() >= 4096 {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut paths = vec![if pattern.starts_with(b"/") {
        PathBuf::from("/")
    } else {
        PathBuf::new()
    }];
    let mut budget = Budget::default();
    for part in pattern.split(|c| *c == b'/').filter(|c| !c.is_empty()) {
        if !part.iter().any(|b| matches!(b, b'?' | b'*' | b'[')) {
            for path in &mut paths {
                path.push(OsStr::from_bytes(part));
            }
            continue;
        }
        let mut next = Vec::new();
        let mask = CString::new(part)?;
        for base in &paths {
            let dir = if base.as_os_str().is_empty() {
                Path::new(".")
            } else {
                base
            };
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries {
                let entry = entry?;
                let child = entry.file_name();
                if child.as_bytes().starts_with(b".") && !part.starts_with(b".") {
                    continue;
                }
                if part == b"*"
                    || owrt_platform::rpcd::fnmatch(&mask, &CString::new(child.as_bytes())?, 2)
                {
                    add(&mut next, base.join(child), &mut budget)?;
                }
            }
        }
        paths = next;
    }
    paths.sort_unstable_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    Ok(paths)
}

pub(super) enum Setting {
    Blacklist,
    Options(Vec<u8>),
}

pub(super) type Options = BTreeMap<Box<[u8]>, Setting>;

fn space(b: u8) -> bool {
    matches!(b, b' ' | 9..=13)
}

fn trim(mut text: &[u8]) -> &[u8] {
    while text.first().is_some_and(|b| space(*b)) {
        text = &text[1..];
    }
    while text.last().is_some_and(|b| space(*b)) {
        text = &text[..text.len() - 1];
    }
    text
}

fn token(text: &[u8]) -> (&[u8], &[u8]) {
    let end = text
        .iter()
        .position(|b| matches!(b, b' ' | b'\t'))
        .unwrap_or(text.len());
    (&text[..end], trim(&text[end..]))
}

fn options(data: &[u8]) -> io::Result<Options> {
    let mut map = BTreeMap::new();
    // A continuation after the pinned fgets limit is a separate command.
    for row in data
        .split_inclusive(|c| *c == b'\n')
        .flat_map(|line| line.chunks(511))
    {
        let end = row
            .iter()
            .position(|b| matches!(b, b'#' | 0))
            .unwrap_or(row.len());
        let (cmd, rest) = token(trim(&row[..end]));
        let (name, value) = token(rest);
        if name.is_empty() {
            continue;
        }
        if map.len() >= MAX_FILES && !map.contains_key(name) {
            return Err(ErrorKind::FileTooLarge.into());
        }
        match cmd {
            b"blacklist" => {
                map.insert(Box::<[u8]>::from(name), Setting::Blacklist);
            }
            b"options" if !value.is_empty() => match map.get_mut(name) {
                Some(Setting::Blacklist) => {}
                Some(Setting::Options(params)) => {
                    params.push(b' ');
                    params.extend_from_slice(value);
                }
                None => {
                    map.insert(name.into(), Setting::Options(value.to_vec()));
                }
            },
            _ => {}
        }
    }
    Ok(map)
}

pub(super) fn config() -> io::Result<Options> {
    match read(Path::new(system::CONFIG), LIMIT) {
        Ok(data) => options(&data),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Options::new()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_config_keys_precedence_and_continuations() {
        let mut data = b" options  a-b \t x=1 #comment\r\noptions\ta-b\ty=2\n".to_vec();
        data.extend_from_slice(b"options a_b old=1\nblacklist a_b\noptions a_b new=2\n");
        data.extend_from_slice(&[b' '; 511]);
        data.extend_from_slice(b"options foo x=\xff\n# disabled\nunknown value\n");
        let map = options(&data).unwrap();
        assert_eq!(map.len(), 3);
        assert!(matches!(map.get(&b"a-b"[..]), Some(Setting::Options(v)) if v==b"x=1 y=2"));
        assert!(matches!(map.get(&b"a_b"[..]), Some(Setting::Blacklist)));
        assert!(matches!(map.get(&b"foo"[..]), Some(Setting::Options(v)) if v==b"x=\xff"));
    }

    #[test]
    fn resource_limits_reject_instead_of_silently_truncating() {
        let mut budget = Budget::default();
        budget.take(LIMIT).unwrap();
        assert!(budget.take(1).is_err());
        assert!(budget.take(usize::MAX).is_err());
        let data = (0..=MAX_FILES)
            .map(|key| format!("blacklist m{key}\n"))
            .collect::<String>();
        assert!(options(data.as_bytes()).is_err());
    }
}
