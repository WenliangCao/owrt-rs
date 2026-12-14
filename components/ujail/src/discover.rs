//! Resolve each candidate once. Bind from the pinned O_PATH descriptor, not
//! by looking up its spelling again. Path aliases still need distinct mounts.
use crate::{
    Result, bad,
    cli::Bind,
    elf::{self, Dependency},
    policy::absolute,
};
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::{
    fd::AsRawFd,
    unix::{ffi::OsStrExt, fs::MetadataExt},
};
use std::path::{Path, PathBuf};

pub fn pin(path: &Path) -> Result<File> {
    Ok(openat2(
        CWD,
        path,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_MAGICLINKS,
    )?
    .into())
}
pub fn fd_path(file: &File) -> String {
    format!("/proc/self/fd/{}", file.as_raw_fd())
}

fn include(pattern: &Path) -> Result<Vec<PathBuf>> {
    let dir = pattern
        .parent()
        .ok_or_else(|| bad("invalid loader include"))?;
    let Some(name) = pattern.file_name() else {
        return Err(bad("loader include without file"));
    };
    let pattern = CString::new(name.as_bytes())?;
    let list = match fs::read_dir(dir) {
        Ok(it) => it,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut matched = Vec::new();
    for entry in list {
        let entry = entry?;
        let name = CString::new(entry.file_name().as_bytes())?;
        if owrt_platform::rpcd::fnmatch(&pattern, &name, 2 | 4) {
            if matched.len() >= 64 {
                return Err(bad("too many loader includes"));
            }
            matched.push(entry.path());
        }
    }
    matched.sort();
    Ok(matched)
}

fn search_paths(initial: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = vec!["/lib".into(), "/lib64".into(), "/usr/lib".into()];
    let mut stack = vec![initial.to_owned()];
    let mut seen = BTreeSet::new();
    let mut budget = 64 * 1024usize;
    while let Some(file) = stack.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        if seen.len() > 64 {
            return Err(bad("loader configuration depth"));
        }
        let fd = match pin(&file) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !fd.metadata()?.is_file() {
            return Err(bad("loader config must be regular"));
        }
        let mut contents = String::new();
        File::open(fd_path(&fd))?
            .take((budget + 1) as u64)
            .read_to_string(&mut contents)?;
        budget = budget
            .checked_sub(contents.len())
            .ok_or_else(|| bad("loader configuration limit"))?;
        let mut dirs = Vec::new();
        for row in contents.lines() {
            let text = row.split('#').next().unwrap_or("").trim();
            if text.is_empty() {
                continue;
            }
            if let Some(pattern) = text.strip_prefix("include ") {
                dirs.extend(include(&absolute(Path::new(pattern.trim()))?)?);
                if dirs.len() + stack.len() > 64 {
                    return Err(bad("loader include count"));
                }
            } else {
                if paths.len() >= 256 {
                    return Err(bad("loader search path count"));
                }
                paths.push(absolute(Path::new(text))?);
            }
        }
        stack.extend(dirs.into_iter().rev());
    }
    Ok(paths)
}

pub struct Pinned {
    pub file: File,
    pub readonly: bool,
}
pub fn resolve(input: Vec<Bind>) -> Result<BTreeMap<PathBuf, Pinned>> {
    const LIMIT: usize = 512;
    let mut mounts = BTreeMap::<PathBuf, Pinned>::new();
    let mut seen = BTreeSet::new();
    let mut libs = BTreeSet::new();
    let mut search = None;
    let mut queue = VecDeque::from(input);
    let mut count = 0usize;
    while let Some(spec) = queue.pop_front() {
        count += 1;
        if count > 2 * LIMIT || queue.len() >= LIMIT || mounts.len() >= LIMIT {
            return Err(bad("dependency limit"));
        }
        let fd = match pin(&spec.source) {
            Ok(file) => file,
            Err(e) if !spec.required && e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(io::Error::new(
                    e.kind(),
                    format!("pin {}: {e}", spec.source.display()),
                ));
            }
        };
        let md = fd.metadata()?;
        let key = (md.dev(), md.ino());
        if let Some(previous) = mounts.get(&spec.target) {
            let old = previous.file.metadata()?;
            if (old.dev(), old.ino()) != key || previous.readonly != spec.readonly {
                return Err(bad(format!(
                    "conflicting mount for {}",
                    spec.target.display()
                )));
            }
            continue;
        }
        if md.is_file() && md.len() >= 4 && seen.insert(key) {
            let file = File::open(fd_path(&fd))?;
            for dependency in elf::inspect(&file)? {
                let path = match dependency {
                    Dependency::Interpreter(path) => path,
                    Dependency::Library(name) => {
                        if !libs.insert(name.clone()) {
                            continue;
                        }
                        if search.is_none() {
                            search = Some(search_paths(Path::new("/etc/ld.so.conf"))?);
                        }
                        search
                            .iter()
                            .flatten()
                            .map(|dir| dir.join(&name))
                            .find(|p| p.is_file())
                            .ok_or_else(|| bad(format!("cannot resolve {}", name.display())))?
                    }
                };
                if queue.len() >= LIMIT {
                    return Err(bad("pending dependencies"));
                }
                queue.push_back(Bind {
                    target: path.clone(),
                    source: path,
                    readonly: true,
                    required: true,
                });
            }
        }
        mounts.insert(
            spec.target,
            Pinned {
                file: fd,
                readonly: spec.readonly,
            },
        );
    }
    Ok(mounts)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_required_is_not_optional() {
        let path = "/no-such-ujail-fixture/absent";
        assert!(
            resolve(vec![Bind::same(path, true, false)])
                .unwrap()
                .is_empty()
        );
        assert!(resolve(vec![Bind::same(path, true, true)]).is_err());
    }
}
