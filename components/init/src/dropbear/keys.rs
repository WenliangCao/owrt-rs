//! Keep host identities inside the existing provider. Its exit status
//! is the only result: no key bytes in memory here, in procd or in logs.
use rustix::fs::{Mode, OFlags, fchmod, open};
use std::{
    fs::{self, File, Metadata},
    io::{self, Error, ErrorKind},
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

const DIR: &str = "/etc/dropbear";
const TOOL: &str = "/usr/bin/dropbearkey";
const TYPES: [&str; 3] = ["ed25519", "ecdsa", "rsa"];

pub(super) fn check_parent(path: &Path) -> io::Result<()> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, Component::RootDir | Component::Normal(_)))
    {
        return Err(Error::other("invalid identity or configuration path"));
    }
    for parent in path.ancestors().skip(1) {
        let meta = fs::symlink_metadata(parent)?;
        if !meta.is_dir() || meta.uid() != 0 || meta.mode() & 0o022 != 0 {
            return Err(Error::other(
                "untrusted identity or configuration directory",
            ));
        }
    }
    Ok(())
}

fn same_inode(before: &Metadata, now: &Metadata) -> bool {
    before.dev() == now.dev() && before.ino() == now.ino()
}

// Never open a selected device or admit a link to an unrelated file.
pub(super) fn file(path: &Path) -> io::Result<Option<File>> {
    check_parent(path)?;
    let before = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !before.is_file() || before.uid() != 0 || before.nlink() != 1 {
        return Err(Error::other("untrusted identity or configuration file"));
    }
    let fd = File::from(open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )?);
    if !same_inode(&before, &fd.metadata()?) {
        return Err(Error::other("file changed while opening"));
    }
    Ok(Some(fd))
}

fn secure(fd: &File) -> io::Result<()> {
    if fd.metadata()?.mode() & 0o7777 != 0o600 {
        fchmod(fd, Mode::RUSR | Mode::WUSR)?;
    }
    Ok(())
}

fn tool(path: &Path, algorithm: Option<&str>) -> io::Result<bool> {
    let mut command = Command::new(TOOL);
    match algorithm {
        Some(kind) => command.args(["-t", kind]),
        None => command.arg("-y"),
    };
    Ok(command
        .arg("-f")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?
        .success())
}

fn valid(path: &Path, fd: &File) -> io::Result<bool> {
    let meta = fd.metadata()?;
    Ok(meta.len() != 0 && tool(path, None)? && same_inode(&meta, &fs::symlink_metadata(path)?))
}

pub(super) fn custom(path: &str) -> bool {
    let path = Path::new(path);
    let Ok(Some(key)) = file(path) else {
        return false;
    };
    if !valid(path, &key).unwrap_or(false) {
        return false;
    }
    // Only verified identities beneath our directory may be repaired.
    if path.parent() == Some(Path::new(DIR)) {
        secure(&key).is_ok()
    } else {
        key.metadata().is_ok_and(|m| m.mode() & 0o7777 == 0o600)
    }
}

// Own only this invocation's private directory. Reused PIDs must not
// clobber stale files on the next cold start or block future repairs.
struct Pending(PathBuf);
impl Pending {
    fn new(directory: &Path) -> io::Result<Self> {
        // Same bounded number of attempts as owrt_uci::sys::mkstemp.
        for suffix in 0..100 {
            let path = directory.join(format!(".owrt-new-{}-{suffix}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(Error::other("unable to reserve identity staging directory"))
    }

    fn install(
        &self,
        kind: &str,
        dest: &Path,
        stage: impl FnOnce(&Path) -> io::Result<bool>,
    ) -> io::Result<bool> {
        let tmp = self.0.join(format!("dropbear_{kind}_host_key"));
        // Some providers leave an incomplete file even on failure.
        if !stage(&tmp)? {
            return Ok(false);
        }
        fs::rename(&tmp, dest)?;
        Ok(true)
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        // The directory is private to this invocation. Like the stock init's
        // `rm -rf`, discard everything the provider left: dropbearkey 2026.95
        // also writes `<key>.pub`, which only the private key is moved past.
        if let Ok(entries) = fs::read_dir(&self.0) {
            for entry in entries.flatten() {
                let _ = fs::remove_file(entry.path());
            }
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn unchanged(path: &Path, previous: Option<&File>) -> io::Result<()> {
    match (previous, file(path)?) {
        (Some(old), Some(new)) if same_inode(&old.metadata()?, &new.metadata()?) => Ok(()),
        (None, None) => Ok(()),
        _ => Err(Error::other("concurrent host identity replacement")),
    }
}

pub(super) fn prepare() -> io::Result<bool> {
    let dir = Path::new(DIR);
    check_parent(dir)?;
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let mut need = vec![];
    for kind in TYPES {
        let dest = dir.join(format!("dropbear_{kind}_host_key"));
        let prior = file(&dest)?;
        if let Some(key) = &prior {
            secure(key)?;
            if valid(&dest, key)? {
                continue;
            }
        }
        need.push((kind, dest, prior));
    }
    let mut ready = need.len() < TYPES.len();
    if !need.is_empty() {
        let pending = Pending::new(dir)?;
        for (kind, dest, prior) in need {
            let installed = pending.install(kind, &dest, |tmp| {
                if !tool(tmp, Some(kind))? {
                    return Ok(false);
                }
                let Some(candidate) = file(tmp)? else {
                    return Ok(false);
                };
                secure(&candidate)?;
                if !valid(tmp, &candidate)? {
                    return Ok(false);
                }
                candidate.sync_all()?;
                unchanged(&dest, prior.as_ref())?;
                Ok(true)
            })?;
            if installed {
                ready = true;
            } else {
                eprintln!("dropbear: key provider did not produce a usable {kind} identity");
                if let Some(fd) = prior
                    && fd.metadata()?.len() == 0
                {
                    unchanged(&dest, Some(&fd))?;
                    fs::remove_file(dest)?;
                }
            }
        }
        drop(pending);
        File::open(dir)?.sync_all()?;
    }
    // The allowlist can be intentionally empty. Never send it to the provider.
    if let Some(fd) = file(&dir.join("authorized_keys"))? {
        secure(&fd)?
    }
    Ok(ready)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_staging_area_survives_partial_output() -> io::Result<()> {
        let root = Pending::new(&std::env::temp_dir())?;
        let stale = Pending::new(&root.0)?;
        let name = "dropbear_rsa_host_key";
        fs::write(stale.0.join(name), b"synthetic old fixture")?;
        let created = Pending::new(&root.0)?;
        let path = created.0.clone();
        assert_ne!(stale.0, path);
        assert!(!created.install("rsa", &stale.0.join(name), |tmp| {
            fs::write(tmp, b"synthetic partial fixture")?;
            Ok(false)
        })?);
        drop(created);
        assert!(!path.exists());
        assert_eq!(fs::read(stale.0.join(name))?, b"synthetic old fixture");
        let retry = Pending::new(&root.0)?;
        assert!(retry.install("rsa", &stale.0.join(name), |tmp| {
            fs::write(tmp, b"synthetic retry")?;
            Ok(true)
        })?);
        assert_eq!(fs::read(stale.0.join(name))?, b"synthetic retry");
        Ok(())
    }
    #[test]
    fn provider_public_key_output_does_not_leave_the_staging_area() -> io::Result<()> {
        let root = Pending::new(&std::env::temp_dir())?;
        for installed in [true, false] {
            let dest = root.0.join(format!("dropbear_ecdsa_host_key.{installed}"));
            let created = Pending::new(&root.0)?;
            let path = created.0.clone();
            // dropbearkey 2026.95 writes the public half next to the key.
            assert_eq!(
                created.install("ecdsa", &dest, |tmp| {
                    fs::write(tmp, b"synthetic key")?;
                    let mut public = tmp.as_os_str().to_owned();
                    public.push(".pub");
                    fs::write(public, b"synthetic public key")?;
                    Ok(installed)
                })?,
                installed
            );
            drop(created);
            assert!(!path.exists(), "staging area left behind");
            assert_eq!(dest.exists(), installed);
        }
        Ok(())
    }
    #[test]
    fn untrusted_paths_are_not_repaired() {
        for path in ["../identity", "/etc/../identity", "not-absolute/fixture"] {
            assert!(check_parent(Path::new(path)).is_err());
        }
    }
}
