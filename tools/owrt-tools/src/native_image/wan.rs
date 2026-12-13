//! Optional callback interpreter for an explicitly qualified native-eleven
//! image. Never infer selection from installed packages or a release number.

use super::{file_mode, install, native_layout, sha, version_of, Owner, STOCK};
use crate::util::{self, ensure, JsonExt, Result};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;

pub const CONTRACT: &str = "netifd-v1";
const HEADER: &[u8] = b"#!/sbin/netifd --wan-event\n";

struct Script {
    path: &'static str,
    package: &'static str,
    stock: &'static str,
    replacement: &'static str,
}

const PAIR: [Script; 2] = [
    Script {
        path: "lib/netifd/dhcp.script",
        package: "netifd",
        stock: "8e15600155a4562f538ec197b3852c04e7401e91eeb93cc9daedfce85b78ead1",
        replacement: "1789022add0bc1b80b76c12b4a4a8e9cce15a08a2689a3a0182c71145f77c702",
    },
    Script {
        path: "lib/netifd/dhcpv6.script",
        package: "odhcp6c",
        stock: "7b5208d7bad126359061bc1c2e6e1e75bab40ac9779070b3064ae4bada9d4de9",
        replacement: "4658bf0e888ed42fa98f4b55852f8aea99534e43b0f8927d96dada5edf733029",
    },
];

pub fn selected(spec: &Value) -> Result<bool> {
    let Some(value) = spec.get("wan_events") else {
        return Ok(false);
    };
    ensure!(
        value == CONTRACT
            && spec["openwrt"] == "25.12.6"
            && native_layout(spec.field("components")?)? == "native-eleven"
            && spec["components"]["netifd"]["reference_elf_sha256"]
                .as_str()
                .is_some_and(|s| util::is_hex(s, 64)),
        "unqualified WAN event configuration"
    );
    Ok(true)
}

impl Script {
    fn record(&self) -> Value {
        json!({
            "path": format!("/{}", self.path),
            "recovery_path": format!("/{STOCK}/{}", self.path),
            "stock_package": self.package, "mode": 0o755,
            "stock_sha256": self.stock, "replacement_sha256": self.replacement,
        })
    }

    fn replacement(
        &self,
        base: &Path,
        owner: &Owner,
        installed: &Map<String, Value>,
    ) -> Result<Vec<u8>> {
        let path = base.join(self.path);
        ensure!(
            fs::symlink_metadata(&path)?.is_file()
                && file_mode(&path)? == 0o755
                && sha(&path)? == self.stock,
            "WAN stock script drift: {}",
            self.path
        );
        let version = version_of(installed, self.package)?;
        let found = owner(base, &format!("/{}", self.path))?;
        ensure!(
            found.ends_with(&format!(" is owned by {}-{version}", self.package)),
            "{found}"
        );
        let bytes = fs::read(&path)?;
        let body = bytes
            .strip_prefix(b"#!/bin/sh\n")
            .ok_or_else(|| util::Error::new("not a stock shell script"))?;
        let candidate = [HEADER, body].concat();
        ensure!(
            util::sha256_bytes(&candidate) == self.replacement,
            "WAN interpreter identity drift: {}",
            self.path
        );
        Ok(candidate)
    }
}

/// Called after accepted-reference checking. This additional check catches a
/// recipe accidentally pinning a stock-only netifd as the event interpreter.
pub(super) fn stage(
    base: &Path,
    payload: &Path,
    owner: &Owner,
    installed: &Map<String, Value>,
    integration: &mut Map<String, Value>,
) -> Result<()> {
    let executable = fs::read(payload.join("sbin/netifd"))?;
    let marker = b"/etc/owrt-dhcp-stock";
    ensure!(
        executable
            .windows(marker.len())
            .any(|window| window == marker),
        "netifd lacks the wan-events interpreter"
    );
    // Validate both first. Never leave a half-converted pair on input drift.
    let scripts = PAIR
        .iter()
        .map(|s| s.replacement(base, owner, installed))
        .collect::<Result<Vec<_>>>()?;
    for (script, bytes) in PAIR.iter().zip(scripts) {
        let path = script.path;
        install(&base.join(path), &payload.join(STOCK).join(path), 0o755)?;
        let target = payload.join(path);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::write(&target, bytes)?;
        util::set_mode(&target, 0o755)?;
        integration.insert(path.into(), script.record());
    }
    Ok(())
}

pub fn verify_inventory(manifest: &Value) -> Result<()> {
    let items = manifest.obj_field("integration_files")?;
    let enabled = selected(manifest)?;
    ensure!(
        items.len() == if enabled { 4 } else { 2 }
            && ["etc/init.d/dnsmasq", "usr/share/acl.d/dnsmasq_acl.json"]
                .into_iter()
                .all(|p| items
                    .get(p)
                    .is_some_and(|i| i["path"] == format!("/{p}").as_str())),
        "unexpected integration files"
    );
    if enabled {
        for script in &PAIR {
            ensure!(
                items.get(script.path) == Some(&script.record()),
                "WAN inventory differs: {}",
                script.path
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    fn recipe() -> Value {
        let mut v =
            util::read_json(&util::repo().join("packaging/image/native-25.12.6.json")).unwrap();
        v["wan_events"] = json!(CONTRACT);
        v
    }

    #[test]
    fn both_or_neither_with_exact_recipe_and_ownership() {
        let mut v = recipe();
        assert!(selected(&v).unwrap());
        assert!(crate::native_check::stock_owners(&v)
            .unwrap()
            .iter()
            .any(|k| k == "odhcp6c"));
        assert!(verify_inventory(&v).is_err());
        for s in &PAIR {
            v["integration_files"][s.path] = s.record();
        }
        verify_inventory(&v).unwrap();
        for field in [
            "path",
            "recovery_path",
            "mode",
            "replacement_sha256",
            "stock_sha256",
            "stock_package",
        ] {
            for s in &PAIR {
                let mut bad = v.clone();
                bad["integration_files"][s.path][field] = json!("wrong");
                assert!(verify_inventory(&bad).is_err(), "{field}");
            }
        }
        let mut no_ref = v.clone();
        no_ref["components"]["netifd"]["reference_elf_sha256"] = Value::Null;
        assert!(selected(&no_ref).is_err());
        for (k, value) in [("wan_events", "unknown"), ("openwrt", "25.12.5")] {
            let mut bad = v.clone();
            bad[k] = json!(value);
            assert!(selected(&bad).is_err());
        }
        v.as_object_mut().unwrap().shift_remove("wan_events");
        assert!(verify_inventory(&v).is_err());
        for s in &PAIR {
            v["integration_files"]
                .as_object_mut()
                .unwrap()
                .shift_remove(s.path);
        }
        verify_inventory(&v).unwrap();
    }

    #[test]
    #[ignore = "needs offline 25.12.6 root and a built SDK interpreter; run tools/wan-events/run.py"]
    fn pinned_release_pair() {
        let base = std::path::PathBuf::from(std::env::var_os("WAN_TEST_RELEASE").unwrap());
        let binary = std::path::PathBuf::from(std::env::var_os("WAN_TEST_BINARY").unwrap());
        let tmp = TempDir::new("wan-pair");
        let payload = tmp.path();
        let executable = payload.join("sbin/netifd");
        let packages = json!({"netifd":{"version":"1"},"odhcp6c":{"version":"2"}});
        let installed = packages.as_object().unwrap();
        let owner = |_: &Path, p: &str| {
            Ok(format!(
                "{p} is owned by {}",
                if p.ends_with("/dhcp.script") {
                    "netifd-1"
                } else {
                    "odhcp6c-2"
                }
            ))
        };
        let mut items = Map::new();
        install(&base.join("sbin/netifd"), &executable, 0o755).unwrap();
        assert!(stage(&base, payload, &owner, installed, &mut items).is_err());
        install(&binary, &executable, 0o755).unwrap();
        let wrong_owner = |_: &Path, p: &str| Ok(format!("{p} is owned by netifd-1"));
        assert!(stage(&base, payload, &wrong_owner, installed, &mut items).is_err());
        assert!(items.is_empty() && !payload.join(PAIR[0].path).exists());
        stage(&base, payload, &owner, installed, &mut items).unwrap();
        assert_eq!(items.len(), 2);
        for s in &PAIR {
            let target = payload.join(s.path);
            assert_eq!(file_mode(&target).unwrap(), 0o755);
            assert_eq!(sha(&target).unwrap(), s.replacement);
            assert_eq!(sha(&payload.join(STOCK).join(s.path)).unwrap(), s.stock);
        }
    }
}
