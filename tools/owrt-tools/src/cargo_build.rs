//! Explicit compiler identity and SDK recipe adaptation for the shared Cargo
//! fork (huacnlee/cargo), which owns build output placement.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::util::{self, ensure, Env, Result};

const LEGACY_TARGET_DIR: &str = " --target-dir $(PKG_BUILD_DIR)/dnsmasq/target";

/// Resolves the actual rustc binary of `channel` and binds it as `RUSTC`.
///
/// A rustup proxy has the same path for every toolchain; naming the real
/// binary keeps Cargo's shared rustc-info cache from selecting another one.
pub fn compiler(channel: &str, env: &mut Env, out: &Path) -> Result<Value> {
    let path = util::run_logged(
        &util::strings(["rustup", "which", "--toolchain", channel, "rustc"]),
        &out.join("rustc-path.log"),
        None,
        Some(env),
    )?;
    let path = fs::canonicalize(path.trim())?;
    env.insert("RUSTC".into(), util::display(&path));
    let version = util::run_logged(
        &[util::display(&path), "-Vv".into()],
        &out.join("rustc-version.log"),
        None,
        Some(env),
    )?;
    let version = version.trim();
    ensure!(
        format!("{version}\n").contains(&format!("release: {channel}\n")),
        "resolved rustc release differs from frozen toolchain"
    );
    Ok(
        json!({"path": util::display(&path), "sha256": util::sha256_file(&path)?, "version": version}),
    )
}

/// Requires the shared Cargo fork and returns its `-V` line.
pub fn require_fork(cargo: &Path, env: &Env, log: &Path) -> Result<String> {
    let version = util::run_logged(&[util::display(cargo), "-V".into()], log, None, Some(env))?;
    let version = version.trim().to_owned();
    ensure!(
        version.contains("huacnlee/cargo"),
        "build requires huacnlee/cargo"
    );
    Ok(version)
}

/// Copies the frozen recipe, removing only the obsolete explicit target
/// directory (legacy recipes); the source snapshot itself is never changed.
pub fn recipe(source: &Path, out: &Path, report: &mut Value) -> Result<PathBuf> {
    let dest = out.join("runner-recipe");
    util::copy_tree(source, &dest)?;
    let makefile = dest.join("Makefile");
    let before = util::read_text(&makefile)?;
    ensure!(
        before.matches(LEGACY_TARGET_DIR).count() <= 1,
        "unexpected historical target-directory arguments"
    );
    let after = before.replace(LEGACY_TARGET_DIR, "");
    ensure!(
        !after.contains("--target-dir")
            && !after.contains("CARGO_TARGET_DIR")
            && !after.contains("mbx"),
        "unrecognized obsolete SDK build adapter"
    );
    fs::write(&makefile, &after)?;
    let changes: Vec<&str> = if before == after {
        Vec::new()
    } else {
        vec!["remove explicit Cargo target-directory argument"]
    };
    report["recipe_adaptation"] = json!({
        "original_sha256": util::sha256_file(&source.join("Makefile"))?,
        "adapted_sha256": util::sha256_file(&makefile)?,
        "changes": changes,
        "output_selection": "Cargo compiler-artifact executable; copied for SDK installation",
        "historical_source_map_modified": false,
    });
    Ok(dest)
}

/// Checks the receipt `pgo-cargo` wrote for the executable it installed.
pub fn verify_output(out: &Path, report: &mut Value) -> Result<()> {
    let path = out.join("cargo-artifact.json");
    ensure!(
        path.is_file(),
        "Cargo executable and platform library receipt missing"
    );
    let receipt = util::read_json(&path)?;
    let installed = PathBuf::from(receipt["installed_elf"].as_str().unwrap_or_default());
    ensure!(
        installed == out.join("cargo-output/dnsmasq-rs")
            && installed.is_file()
            && receipt["sha256"] == util::sha256_file(&installed)?.as_str(),
        "installed Cargo executable identity differs"
    );
    let libraries = receipt["platform_rlibs"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut same = !libraries.is_empty();
    for item in &libraries {
        let library = Path::new(item["path"].as_str().unwrap_or_default());
        same &= library.is_file()
            && Some(fs::metadata(library)?.len()) == item["bytes"].as_u64()
            && item["sha256"] == util::sha256_file(library)?.as_str();
    }
    ensure!(same, "Cargo platform library identity differs");
    let reused = receipt["compiler_artifact"]["fresh"] == true;
    report["cargo_output"] = json!({
        "receipt_sha256": util::sha256_file(&path)?, "sha256": receipt["sha256"],
        "executable_reused": reused, "platform_reused": receipt["platform_artifact"]["fresh"],
        "platform_rlibs": receipt["platform_rlibs"],
    });
    if let Some(mapping) = report.get_mut("link_map") {
        if mapping["bytes"].as_u64().unwrap_or(0) > 0 {
            mapping["status"] = json!("retained");
        } else {
            ensure!(reused, "same-build linker map was not produced");
            mapping["status"] = json!("not produced because Cargo reused the executable");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    #[test]
    fn recipe_drops_only_the_legacy_target_directory() {
        let temp = TempDir::new("cargo-recipe");
        let source = temp.path().join("recipe");
        fs::create_dir(&source).unwrap();
        fs::write(
            source.join("Makefile"),
            "\t$(V1_CARGO) build --bin dnsmasq-rs --target-dir $(PKG_BUILD_DIR)/dnsmasq/target\n",
        )
        .unwrap();
        fs::write(source.join("static-pie-linker.py"), "kept").unwrap();
        let out = temp.path().join("out");
        fs::create_dir(&out).unwrap();
        let mut report = json!({});
        let dest = recipe(&source, &out, &mut report).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("Makefile")).unwrap(),
            "\t$(V1_CARGO) build --bin dnsmasq-rs\n"
        );
        assert_eq!(
            fs::read_to_string(dest.join("static-pie-linker.py")).unwrap(),
            "kept"
        );
        assert_eq!(
            report["recipe_adaptation"]["changes"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        fs::write(
            source.join("Makefile"),
            "\tCARGO_TARGET_DIR=x $(V1_CARGO) build\n",
        )
        .unwrap();
        let out = temp.path().join("out2");
        fs::create_dir(&out).unwrap();
        assert!(recipe(&source, &out, &mut report)
            .unwrap_err()
            .to_string()
            .contains("obsolete SDK build adapter"));
    }

    #[test]
    fn missing_link_map_is_accepted_only_for_a_reused_executable() {
        let temp = TempDir::new("cargo-output");
        let out = fs::canonicalize(temp.path()).unwrap();
        fs::create_dir(out.join("cargo-output")).unwrap();
        let elf = out.join("cargo-output/dnsmasq-rs");
        fs::write(&elf, "elf").unwrap();
        let rlib = out.join("libdnsmasq_platform.rlib");
        fs::write(&rlib, "rlib").unwrap();
        for fresh in [true, false] {
            let receipt = json!({"installed_elf": util::display(&elf), "sha256": util::sha256_file(&elf).unwrap(),
                "compiler_artifact": {"fresh": fresh}, "platform_artifact": {"fresh": fresh},
                "platform_rlibs": [{"path": util::display(&rlib), "bytes": 4, "sha256": util::sha256_file(&rlib).unwrap()}]});
            util::write_json(&out.join("cargo-artifact.json"), &receipt).unwrap();
            let mut report = json!({"link_map": {"bytes": 0}});
            let result = verify_output(&out, &mut report);
            assert_eq!(result.is_ok(), fresh, "fresh={fresh}");
        }
        fs::write(&rlib, "changed").unwrap();
        let mut report = json!({});
        assert!(verify_output(&out, &mut report)
            .unwrap_err()
            .to_string()
            .contains("platform library"));
    }
}
