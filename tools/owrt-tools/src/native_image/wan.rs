//! Optional netifd applets for an explicitly qualified native-eleven
//! image. Never infer selection from installed packages or a release number.

use super::{file_mode, install, native_layout, sha, version_of, Owner, STOCK};
use crate::util::{self, ensure, JsonExt, Result};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;

pub const CONTRACT: &str = "netifd-v1";
const HEADER: &[u8] = b"#!/sbin/netifd --wan-event\n";

struct Script {
    header: &'static [u8],
    path: &'static str,
    package: &'static str,
    stock: &'static str,
    replacement: &'static str,
}

const PAIR: [Script; 2] = [
    Script {
        header: HEADER,
        path: "lib/netifd/dhcp.script",
        package: "netifd",
        stock: "8e15600155a4562f538ec197b3852c04e7401e91eeb93cc9daedfce85b78ead1",
        replacement: "1789022add0bc1b80b76c12b4a4a8e9cce15a08a2689a3a0182c71145f77c702",
    },
    Script {
        header: HEADER,
        path: "lib/netifd/dhcpv6.script",
        package: "odhcp6c",
        stock: "7b5208d7bad126359061bc1c2e6e1e75bab40ac9779070b3064ae4bada9d4de9",
        replacement: "4658bf0e888ed42fa98f4b55852f8aea99534e43b0f8927d96dada5edf733029",
    },
];

const WIFI: Script = Script {
    header: b"#!/sbin/netifd --wifi\n",
    path: "sbin/wifi",
    package: "wifi-scripts",
    stock: "44e8d36504c097484a6053a5d7b5604e33a2116be2c4ac12f2e799eaa37cd8c9",
    replacement: "242e1aa20356404cab067dc09b3dd7a260ab8cf0c02d95c624872b4fc67d3dd7",
};

pub fn selected(spec: &Value) -> Result<bool> {
    enabled(spec, "wan_events")
}
pub fn wireless(spec: &Value) -> Result<bool> {
    enabled(spec, "wireless_control")
}
fn enabled(spec: &Value, key: &str) -> Result<bool> {
    let Some(value) = spec.get(key) else {
        return Ok(false);
    };
    ensure!(
        value == CONTRACT
            && spec["openwrt"] == "25.12.6"
            && native_layout(spec.field("components")?)? == "native-eleven"
            && spec["components"]["netifd"]["reference_elf_sha256"]
                .as_str()
                .is_some_and(|s| util::is_hex(s, 64)),
        "unqualified netifd applet: {key}"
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
            "netifd stock script drift: {}",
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
        let candidate = [self.header, body].concat();
        ensure!(
            util::sha256_bytes(&candidate) == self.replacement,
            "netifd interpreter identity drift: {}",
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
    install_scripts(
        base,
        payload,
        owner,
        installed,
        integration,
        &PAIR,
        b"/etc/owrt-dhcp-stock",
    )
}

pub(super) fn stage_wireless(
    base: &Path,
    payload: &Path,
    owner: &Owner,
    installed: &Map<String, Value>,
    integration: &mut Map<String, Value>,
) -> Result<()> {
    for line in include_str!("../../../wireless/profile.sha256").lines() {
        let (expected, path) = line
            .split_once("  ")
            .ok_or_else(|| util::Error::new("invalid wireless profile"))?;
        let source = base.join(path);
        ensure!(
            fs::symlink_metadata(&source)?.is_file() && sha(&source)? == expected,
            "wireless profile drift: {path}"
        );
    }
    install_scripts(
        base,
        payload,
        owner,
        installed,
        integration,
        &[WIFI],
        b"/etc/owrt-wireless-stock",
    )
}

fn install_scripts(
    base: &Path,
    payload: &Path,
    owner: &Owner,
    installed: &Map<String, Value>,
    integration: &mut Map<String, Value>,
    records: &[Script],
    marker: &[u8],
) -> Result<()> {
    let executable = fs::read(payload.join("sbin/netifd"))?;
    ensure!(
        executable
            .windows(marker.len())
            .any(|window| window == marker),
        "netifd lacks the requested interpreter"
    );
    // Validate the entire script set before staging any member.
    let scripts = records
        .iter()
        .map(|s| s.replacement(base, owner, installed))
        .collect::<Result<Vec<_>>>()?;
    for (script, bytes) in records.iter().zip(scripts) {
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

fn scripts(manifest: &Value) -> Result<Vec<&'static Script>> {
    let mut list = Vec::new();
    if selected(manifest)? {
        list.extend(&PAIR);
    }
    if wireless(manifest)? {
        list.push(&WIFI);
    }
    Ok(list)
}

pub fn verify_inventory(manifest: &Value) -> Result<()> {
    let items = manifest.obj_field("integration_files")?;
    let expected = scripts(manifest)?;
    ensure!(
        items.len() == 2 + expected.len()
            && ["etc/init.d/dnsmasq", "usr/share/acl.d/dnsmasq_acl.json"]
                .into_iter()
                .all(|p| items
                    .get(p)
                    .is_some_and(|i| i["path"] == format!("/{p}").as_str())),
        "unexpected integration files"
    );
    for script in expected {
        ensure!(
            items.get(script.path) == Some(&script.record()),
            "netifd applet inventory differs: {}",
            script.path
        );
    }
    Ok(())
}

/// Both the image and offline trial archive must agree with the order
/// enforced by owrt-recover-c. An unordered path map alone loses that fact.
pub fn verify_recovery_order(manifest: &Value, stock: &str) -> Result<()> {
    let expected = scripts(manifest)?;
    if expected.is_empty() {
        return Ok(());
    }
    ensure!(
        stock.lines().count() == 13 + expected.len()
            && manifest["stock_manifest_sha256"] == util::sha256_bytes(stock.as_bytes()).as_str(),
        "netifd applet recovery set differs from release"
    );
    let mut rows = stock.lines();
    for script in expected {
        let row = format!("{}  /{STOCK}/{}", script.stock, script.path);
        ensure!(
            rows.next() == Some(row.as_str()),
            "restore netifd applets before C netifd"
        );
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn add_test_records(v: &mut Value) {
    for script in &PAIR {
        v["integration_files"][script.path] = script.record();
    }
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
    fn qualified_wifi_alone_or_after_both_wan_callbacks() {
        for wan in [false, true] {
            let mut v = recipe();
            if wan {
                add_test_records(&mut v);
            } else {
                v.as_object_mut().unwrap().shift_remove("wan_events");
            }
            v["wireless_control"] = json!(CONTRACT);
            assert!(verify_inventory(&v).is_err());
            v["integration_files"][WIFI.path] = WIFI.record();
            verify_inventory(&v).unwrap();
            assert!(crate::native_check::stock_owners(&v)
                .unwrap()
                .iter()
                .any(|k| k == "wifi-scripts"));
            let mut rows: Vec<_> = scripts(&v)
                .unwrap()
                .iter()
                .map(|s| format!("{}  /{STOCK}/{}\n", s.stock, s.path))
                .collect();
            rows.push("remainder\n".repeat(13));
            let original = rows.concat();
            v["stock_manifest_sha256"] = json!(util::sha256_bytes(original.as_bytes()));
            verify_recovery_order(&v, &original).unwrap();
            rows.reverse();
            let bad = rows.concat();
            v["stock_manifest_sha256"] = json!(util::sha256_bytes(bad.as_bytes()));
            assert!(verify_recovery_order(&v, &bad).is_err());
            v["integration_files"][WIFI.path]["replacement_sha256"] = json!(WIFI.stock);
            assert!(verify_inventory(&v).is_err());
            v["wireless_control"] = json!("future");
            assert!(wireless(&v).is_err());
        }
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
        add_test_records(&mut v);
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
        let prefix: String = PAIR
            .iter()
            .map(|s| format!("{}  /{STOCK}/{}\n", s.stock, s.path))
            .collect();
        let other = "remainder\n".repeat(13);
        let stock = format!("{prefix}{other}");
        v["stock_manifest_sha256"] = json!(util::sha256_bytes(stock.as_bytes()));
        verify_recovery_order(&v, &stock).unwrap();
        let swapped = format!("{other}{prefix}");
        v["stock_manifest_sha256"] = json!(util::sha256_bytes(swapped.as_bytes()));
        assert!(verify_recovery_order(&v, &swapped).is_err());
        assert!(verify_recovery_order(&v, &stock).is_err());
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
        let apk = std::path::PathBuf::from(std::env::var_os("WAN_TEST_APK").unwrap());
        let installed = super::super::installed_packages(&apk, &base).unwrap();
        let owner = super::super::apk_owner(&apk);
        let mut items = Map::new();
        install(&base.join("sbin/netifd"), &executable, 0o755).unwrap();
        assert!(stage(&base, payload, &owner, &installed, &mut items).is_err());
        install(&binary, &executable, 0o755).unwrap();
        let wrong_owner = |root: &Path, p: &str| {
            if p.ends_with("/dhcp.script") {
                owner(root, p)
            } else {
                Ok(format!("{p} is owned by netifd-1"))
            }
        };
        assert!(stage(&base, payload, &wrong_owner, &installed, &mut items).is_err());
        assert!(items.is_empty() && !payload.join(PAIR[0].path).exists());
        stage(&base, payload, &owner, &installed, &mut items).unwrap();
        assert_eq!(items.len(), 2);
        for s in &PAIR {
            let target = payload.join(s.path);
            assert_eq!(file_mode(&target).unwrap(), 0o755);
            assert_eq!(sha(&target).unwrap(), s.replacement);
            assert_eq!(sha(&payload.join(STOCK).join(s.path)).unwrap(), s.stock);
        }
        archive_trial(&base, payload, items);
    }

    #[test]
    #[ignore = "needs offline root and SDK interpreters; run tools/wireless/check.py --matrix"]
    fn pinned_wireless_applet() {
        let path = |name| std::path::PathBuf::from(std::env::var_os(name).unwrap());
        let base = path("OWRT_WIFI_ROOT");
        let matrix = path("OWRT_WIFI_MATRIX");
        let apk = path("OWRT_WIFI_APK");
        let installed = super::super::installed_packages(&apk, &base).unwrap();
        let owner = super::super::apk_owner(&apk);
        for version in ["native", "combined"] {
            let tmp = TempDir::new("wireless-release");
            let payload = tmp.path();
            let exe = payload.join("sbin/netifd");
            let mut items = Map::new();
            for wrong in ["base", "plain"] {
                install(&matrix.join(wrong), &exe, 0o755).unwrap();
                assert!(stage_wireless(&base, payload, &owner, &installed, &mut items).is_err());
            }
            install(&matrix.join(version), &exe, 0o755).unwrap();
            let foreign = |_: &Path, _: &str| Ok("/sbin/wifi is owned by vendor-1".into());
            assert!(stage_wireless(&base, payload, &foreign, &installed, &mut items).is_err());
            assert!(items.is_empty() && !payload.join(WIFI.path).exists());
            if version == "combined" {
                stage(&base, payload, &owner, &installed, &mut items).unwrap();
            }
            stage_wireless(&base, payload, &owner, &installed, &mut items).unwrap();
            let active = payload.join(WIFI.path);
            let stock = payload.join(STOCK).join(WIFI.path);
            assert_eq!(file_mode(&active).unwrap(), 0o755);
            assert_eq!(sha(&active).unwrap(), WIFI.replacement);
            assert_eq!(file_mode(&stock).unwrap(), 0o755);
            assert_eq!(sha(&stock).unwrap(), WIFI.stock);
            assert_eq!(items.len(), if version == "combined" { 3 } else { 1 });
            archive_trial(&base, payload, items);
        }
    }

    /// The release and all stock copies must also be usable by the offline
    /// recovery archive gate. Synthetic config and rollback bytes only.
    fn archive_trial(base: &Path, payload: &Path, pair: Map<String, Value>) {
        use crate::device::{trial_prepare, TrialArgs};

        let tmp = TempDir::new("wan-offline-trial");
        let out = tmp.path();
        let meta = "usr/share/owrt-control-plane";
        let old = base.join(meta);
        let new = payload.join(meta);
        fs::create_dir_all(&new).unwrap();
        let mut release = util::read_json(&old.join("release.json")).unwrap();
        let originals = util::read_text(&old.join("stock.sha256")).unwrap();
        for path in util::sum_map(&originals).unwrap().keys() {
            let path = path.trim_start_matches('/');
            install(&base.join(path), &payload.join(path), 0o755).unwrap();
        }
        let recover = "usr/sbin/owrt-recover-c";
        install(
            &util::repo().join("packaging/image/owrt-recover-c"),
            &payload.join(recover),
            0o755,
        )
        .unwrap();
        let mut marker = "wan_events";
        if pair.contains_key(PAIR[0].path) {
            release["wan_events"] = json!(CONTRACT);
        }
        if pair.contains_key(WIFI.path) {
            release["wireless_control"] = json!(CONTRACT);
            marker = "wireless_control";
        }
        release["integration_files"]
            .as_object_mut()
            .unwrap()
            .extend(pair);
        let hash = sha(&payload.join("sbin/netifd")).unwrap();
        release["components"]["netifd"]["rust_sha256"] = json!(hash);
        release["components"]["netifd"]["reference_elf_sha256"] = json!(hash);
        let args = TrialArgs {
            config: out.join("empty.tar.gz"),
            manifest: out.join("manifest.json"),
            bounded: out.join("bounded"),
            output: out.join("trial.tar.gz"),
            rootfs: payload.to_owned(),
            rollback_image: out.join("synthetic.bin"),
            rollback_sha256: util::sha256_bytes(b"synthetic rollback"),
            rollback_version: "v0.4.1".into(),
        };
        fs::write(&args.rollback_image, "synthetic rollback").unwrap();
        fs::write(&args.bounded, "#!/bin/sh\nexit 1\n").unwrap();
        tar::Builder::new(flate2::write::GzEncoder::new(
            fs::File::create(&args.config).unwrap(),
            flate2::Compression::default(),
        ))
        .into_inner()
        .unwrap()
        .finish()
        .unwrap();
        let mut rows = scripts(&release)
            .unwrap()
            .iter()
            .map(|s| format!("{}  /{STOCK}/{}\n", s.stock, s.path))
            .collect::<Vec<_>>();
        rows.push(originals);
        let write = |first: usize, retain: bool| {
            let mut order = rows.clone();
            order.swap(0, first);
            let stock = order.concat();
            fs::write(new.join("stock.sha256"), &stock).unwrap();
            let mut inside = release.clone();
            inside["stock_manifest_sha256"] = json!(util::sha256_bytes(stock.as_bytes()));
            util::write_json(&new.join("release.json"), &inside).unwrap();
            let mut outside = inside;
            outside["deployment_layout"] = json!("native-eleven");
            outside["image"] = json!({"sha256": "a".repeat(64)});
            if !retain {
                outside.as_object_mut().unwrap().shift_remove(marker);
            }
            util::write_json(&args.manifest, &outside).unwrap();
        };
        write(0, false);
        assert!(trial_prepare(&args).is_err());
        write(1, true);
        assert!(trial_prepare(&args).is_err());
        write(0, true);
        let result = trial_prepare(&args).unwrap();
        assert_eq!(result["original_members_preserved"], 0);
        assert!(args.output.is_file());
    }
}
