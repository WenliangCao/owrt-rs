//! Enable/disable must never replace a regular file, a foreign symlink,
//! or an rc entry which only happens to have a matching suffix.

use crate::catalog::Spec;
use std::fs;
use std::io::{self, Error, ErrorKind};
use std::os::unix::fs::symlink;
use std::path::Path;

fn owned(dir: &Path, name: &str, target: &Path) -> io::Result<bool> {
    match fs::read_link(dir.join(name)) {
        Ok(v) if v == target => Ok(true),
        Ok(_) => Err(Error::other("foreign rc.d link")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn belongs(name: &str, service: &str) -> bool {
    matches!(name.as_bytes(),[b'S'|b'K', b'0'..=b'9',b'0'..=b'9',suffix @ ..] if suffix==service.as_bytes())
}

pub fn change(dir: &Path, spec: Spec, action: &str) -> io::Result<bool> {
    let target = Path::new("../init.d").join(spec.name);
    if action == "disable" {
        let mut links = vec![];
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if let Some(name) = entry.file_name().to_str()
                && belongs(name, spec.name)
                && owned(dir, name, &target)?
            {
                links.push(entry.path());
            }
        }
        for link in links {
            fs::remove_file(link)?;
        }
        return Ok(true);
    }
    let mut missing = vec![];
    for name in spec.links() {
        if !owned(dir, &name, &target)? {
            missing.push(name);
        }
    }
    if action == "enabled" {
        return Ok(missing.is_empty());
    }
    if action != "enable" {
        return Err(Error::other("unknown link action"));
    }
    for (n, name) in missing.iter().enumerate() {
        if let Err(e) = symlink(&target, dir.join(name)) {
            for earlier in &missing[..n] {
                if owned(dir, earlier, &target).is_ok_and(|yes| yes) {
                    let _ = fs::remove_file(dir.join(earlier));
                }
            }
            return Err(e);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::UNITS;
    #[test]
    fn both_links_required_and_unrelated_owners_survive() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("owrt-links-{}", std::process::id()));
        fs::create_dir(&root)?;
        let unit = *UNITS.iter().find(|u| u.name == "odhcpd").unwrap();
        let other = root.join("S01notodhcpd");
        fs::write(&other, b"mine")?;
        assert!(!change(&root, unit, "enabled")?);
        let stop = root.join("K85odhcpd");
        fs::write(&stop, b"mine")?;
        assert!(change(&root, unit, "enable").is_err());
        assert!(!root.join("S35odhcpd").is_symlink());
        fs::remove_file(&stop)?;
        assert!(change(&root, unit, "enable")?);
        assert!(change(&root, unit, "enabled")?);
        assert_eq!(fs::read_link(&stop)?, Path::new("../init.d/odhcpd"));
        symlink("../init.d/other", root.join("S99odhcpd"))?;
        assert!(change(&root, unit, "disable").is_err());
        assert!(change(&root, unit, "enabled")?);
        fs::remove_file(root.join("S99odhcpd"))?;
        assert!(change(&root, unit, "disable")?);
        assert!(!change(&root, unit, "enabled")?);
        assert_eq!(fs::read(other)?, b"mine");
        fs::remove_dir_all(root)
    }
}
