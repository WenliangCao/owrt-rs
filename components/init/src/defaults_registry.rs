//! Single ABI for the first-boot hooks shared by stage and dispatch.
//! Keep source filenames and program action tokens stable.
use std::{fs, io, path::Path};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hook {
    Bridges,
    Ula,
    Duid,
    LogSettings,
    RpcdSocket,
}

pub struct Spec {
    pub path: &'static str,
    pub action: &'static str,
    // Optional only when the old hook was not shipped on this source image.
    pub optional: bool,
}

impl Spec {
    pub fn descriptor(&self, program: &str) -> String {
        format!("#!/bin/sh\nexec {program} {}\n", self.action)
    }
}

impl Hook {
    pub const ALL: [Self; 5] = [
        Self::Bridges,
        Self::Ula,
        Self::Duid,
        Self::LogSettings,
        Self::RpcdSocket,
    ];

    pub fn from_action(action: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|hook| hook.spec().action == action)
    }

    pub const fn spec(self) -> Spec {
        let (path, action, optional) = match self {
            Self::Bridges => (
                "etc/uci-defaults/11_network-migrate-bridges",
                "--bridge-default",
                false,
            ),
            Self::Ula => (
                "etc/uci-defaults/12_network-generate-ula",
                "--network-ula-default",
                false,
            ),
            Self::Duid => (
                "etc/uci-defaults/14_network-generate-duid",
                "--network-duid-default",
                false,
            ),
            Self::LogSettings => (
                "etc/uci-defaults/06-owrt-log-settings",
                "--log-settings-default",
                true,
            ),
            Self::RpcdSocket => (
                "etc/uci-defaults/50-migrate-rpcd-ubus-sock.sh",
                "--rpcd-socket-default",
                false,
            ),
        };
        Spec {
            path,
            action,
            optional,
        }
    }
}

pub fn present_defaults(rom: &Path) -> io::Result<Vec<Hook>> {
    let mut defaults = Vec::new();
    for hook in Hook::ALL {
        let spec = hook.spec();
        match fs::symlink_metadata(rom.join(spec.path)) {
            Ok(meta) if meta.is_file() => defaults.push(hook),
            Ok(_) => {
                return Err(io::Error::other(format!(
                    "expected ordinary defaults source: {}",
                    spec.path
                )));
            }
            Err(error) if spec.optional && error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
    }
    Ok(defaults)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn stock_keeps_four_runtime_defaults_and_release_adds_only_its_original_hook() {
        let template = std::env::temp_dir().join("owrt-default-registry-XXXXXX");
        let (file, path) = owrt_uci::sys::mkstemp(template.to_str().unwrap()).unwrap();
        drop(file);
        fs::remove_file(&path).unwrap();
        let root = Path::new(&path);
        fs::create_dir_all(root.join("etc/uci-defaults")).unwrap();
        for hook in Hook::ALL {
            if !hook.spec().optional {
                fs::write(root.join(hook.spec().path), b"inert original").unwrap();
            }
        }
        let stock = present_defaults(root).unwrap();
        assert_eq!(
            stock,
            [Hook::Bridges, Hook::Ula, Hook::Duid, Hook::RpcdSocket]
        );
        let log = root.join(Hook::LogSettings.spec().path);
        std::os::unix::fs::symlink("not-a-source", &log).unwrap();
        assert!(present_defaults(root).is_err());
        fs::remove_file(&log).unwrap();
        fs::write(log, b"inert release original").unwrap();
        assert_eq!(present_defaults(root).unwrap(), Hook::ALL);
        fs::remove_file(root.join(Hook::Duid.spec().path)).unwrap();
        assert!(present_defaults(root).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exact_first_boot_paths_and_argv_have_one_owner_each() {
        let mut paths = BTreeSet::new();
        let mut actions = BTreeSet::new();
        for (hook, path, action, optional) in [
            (
                Hook::Bridges,
                "etc/uci-defaults/11_network-migrate-bridges",
                "--bridge-default",
                false,
            ),
            (
                Hook::Ula,
                "etc/uci-defaults/12_network-generate-ula",
                "--network-ula-default",
                false,
            ),
            (
                Hook::Duid,
                "etc/uci-defaults/14_network-generate-duid",
                "--network-duid-default",
                false,
            ),
            (
                Hook::LogSettings,
                "etc/uci-defaults/06-owrt-log-settings",
                "--log-settings-default",
                true,
            ),
            (
                Hook::RpcdSocket,
                "etc/uci-defaults/50-migrate-rpcd-ubus-sock.sh",
                "--rpcd-socket-default",
                false,
            ),
        ] {
            let spec = hook.spec();
            assert_eq!(Hook::from_action(action), Some(hook));
            assert_eq!(
                (spec.path, spec.action, spec.optional),
                (path, action, optional)
            );
            let pins = include_str!("../examples/originals.sha256");
            assert_eq!(
                pins.lines()
                    .filter(|pin| pin.get(66..) == Some(path))
                    .count(),
                1
            );
            assert_eq!(
                spec.descriptor("/usr/libexec/owrt-init"),
                format!("#!/bin/sh\nexec /usr/libexec/owrt-init {action}\n")
            );
            assert!(paths.insert(spec.path));
            assert!(actions.insert(spec.action));
        }
        assert_eq!(paths.len(), Hook::ALL.len());
        assert_eq!(Hook::from_action("--unknown-default"), None);
    }
}
