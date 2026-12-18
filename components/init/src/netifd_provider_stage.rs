use std::{fs, io, path::Path};

pub(super) fn link(output: &Path, binary: &Path) -> io::Result<()> {
    let directory = output.join("lib/netifd/proto");
    fs::create_dir_all(&directory)?;
    for name in ["dhcp.sh", "dhcpv6.sh", "ppp.sh"] {
        fs::hard_link(binary, directory.join(name))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::time::SystemTime;

    #[test]
    fn preserves_installed_names_as_native_executable_hardlinks() {
        let time = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "owrt-netifd-providers-{}-{time}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let binary = root.join("inert");
        fs::write(&binary, b"not executed").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        link(&root, &binary).unwrap();
        for path in [
            "lib/netifd/proto/dhcp.sh",
            "lib/netifd/proto/dhcpv6.sh",
            "lib/netifd/proto/ppp.sh",
        ] {
            let metadata = fs::symlink_metadata(root.join(path)).unwrap();
            assert!(metadata.is_file());
            assert_eq!(metadata.ino(), fs::metadata(&binary).unwrap().ino());
            assert_eq!(metadata.mode() & 0o777, 0o755);
        }
        assert!(link(&root, &binary).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
