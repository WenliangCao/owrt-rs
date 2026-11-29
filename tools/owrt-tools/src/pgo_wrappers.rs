//! The two programs the unchanged dnsmasq SDK recipe executes during a PGO
//! build. `ci-build-dnsmasq` copies this binary under the names below; the
//! binary dispatches on its own name, so the recipe sees a plain executable.
//!
//! * `pgo-cargo` (the recipe's `$(V1_CARGO)`): appends exactly one profile
//!   flag set after the recipe's own RUSTFLAGS and records a receipt.
//! * `map-cc` (the recipe's target compiler): adds `-Wl,-Map=` to the final
//!   static PIE link only; code generation flags are unchanged.
//!
//! With the shared Cargo fork the output directory belongs to Cargo, so a
//! plan with `install_elf` runs the build itself and copies the executable
//! Cargo reports (never a guessed cache path) to where the recipe installs it.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{json, Map, Value};

use crate::util::{self, bail, ensure, Env, Result};

pub const PGO_CARGO: &str = "pgo-cargo";
pub const MAP_CC: &str = "map-cc";

/// Variables that would change code generation behind the recipe's back.
const OVERRIDES: [&str; 5] = [
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "LLVM_PROFILE_FILE",
    "CARGO_TARGET_DIR",
];

fn sha(path: &str) -> Result<String> {
    util::sha256_file(Path::new(path))
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .ok_or_else(|| util::Error::new(format!("PGO plan field missing: {key}")))
}

/// Validates the SDK Cargo invocation against the plan and returns the
/// receipt, or `None` for the toolchain's `--version` probe.
pub fn prepare(
    plan: &Value,
    argv: &[String],
    env: &Env,
    wrapper_sha256: &str,
) -> Result<Option<Value>> {
    if argv == ["--version"] || argv == ["-V"] {
        return Ok(None);
    }
    let build = Path::new(field(plan, "build_dir")?);
    let expected_argv = [
        "build".to_owned(),
        "--release".into(),
        "--frozen".into(),
        "--manifest-path".into(),
        util::display(&build.join("dnsmasq/Cargo.toml")),
        "--bin".into(),
        "dnsmasq-rs".into(),
    ];
    ensure!(argv == expected_argv, "unexpected SDK Cargo invocation");
    let adapter = &plan["build_adapter"];
    ensure!(
        adapter.is_object()
            && !adapter.as_object().unwrap().is_empty()
            && sha(field(adapter, "path")?).ok().as_deref() == adapter["sha256"].as_str(),
        "Cargo build adapter identity missing or changed"
    );
    let expected = plan["recipe_environment"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for (name, value) in &expected {
        ensure!(
            env.get(name).map(String::as_str) == value.as_str(),
            "unexpected SDK recipe environment: {name}"
        );
    }
    for (name, value) in env {
        let profile = name.starts_with("CARGO_PROFILE_") && name != "CARGO_PROFILE_RELEASE_PANIC";
        ensure!(
            value.is_empty() || !(OVERRIDES.contains(&name.as_str()) || profile),
            "unexpected compiler/profile override: {name}"
        );
    }
    // The runner binds the real compiler binary: a rustup proxy path is the
    // same for every toolchain, and the shared cache keys on RUSTC.
    let rustc = env.get("RUSTC").filter(|value| !value.is_empty());
    if let Some(rustc) = rustc {
        ensure!(
            expected.get("RUSTC").and_then(Value::as_str) == Some(rustc.as_str())
                && rustc.starts_with('/')
                && plan["rustc_sha256"] == sha(rustc)?.as_str(),
            "resolved RUSTC identity differs from build plan"
        );
    }
    let linker = env
        .get("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER")
        .ok_or_else(|| util::Error::new("SDK recipe did not set the static PIE linker"))?;
    let linker_sha = sha(linker)?;
    ensure!(
        plan["static_pie_linker_sha256"] == linker_sha.as_str(),
        "static PIE linker identity changed"
    );
    let mapping = plan.get("map_compiler").filter(|value| !value.is_null());
    if let Some(mapping) = mapping {
        let same = |variable: &str, key: &str| {
            env.get(variable).map(String::as_str) == mapping[key].as_str()
        };
        let identical = |path: &str, key: &str| -> bool {
            mapping[path].as_str().and_then(|p| sha(p).ok()).as_deref() == mapping[key].as_str()
        };
        ensure!(
            same("DNSMASQ_STATIC_PIE_CC", "wrapper")
                && same("PERF_SDK_CC", "sdk_cc")
                && same("PERF_LINK_MAP", "output_path")
                && identical("wrapper", "wrapper_sha256")
                && identical("sdk_cc", "sdk_cc_sha256"),
            "link-map wrapper or SDK compiler identity changed"
        );
    }
    let recipe_flags = env.get("RUSTFLAGS").cloned().unwrap_or_default();
    ensure!(
        !recipe_flags.contains("profile-") && !recipe_flags.contains("pgo-"),
        "recipe already supplies PGO flags"
    );
    let mode = plan["mode"].as_str().unwrap_or("use");
    let (added, identity) = match mode {
        "generate" => {
            ensure!(
                !["profile", "profile_sha256", "profile_bytes"]
                    .iter()
                    .any(|key| plan.get(*key).is_some()),
                "instrumentation must not consume a profile"
            );
            let directory = field(plan, "profile_output_dir")?;
            ensure!(
                directory.starts_with('/') && !directory.chars().any(char::is_whitespace),
                "invalid instrumentation profile output directory"
            );
            (
                format!("-Cprofile-generate={directory}"),
                json!({"profile_output_dir": directory}),
            )
        }
        "use" => {
            let profile = field(plan, "profile")?;
            let size = std::fs::metadata(profile).map(|meta| meta.len()).ok();
            ensure!(
                profile.starts_with('/')
                    && !profile.chars().any(char::is_whitespace)
                    && size.is_some()
                    && plan["profile_bytes"].as_u64() == size
                    && plan["profile_sha256"] == sha(profile)?.as_str(),
                "frozen PGO profile identity changed"
            );
            (
                format!("-Cprofile-use={profile} -Cllvm-args=-pgo-warn-missing-function"),
                json!({"profile_sha256": plan["profile_sha256"], "profile_bytes": plan["profile_bytes"]}),
            )
        }
        "plain" => (String::new(), json!({})),
        _ => bail!("unknown PGO mode"),
    };
    let mut receipt = Map::new();
    receipt.insert("mode".into(), json!(mode));
    receipt.insert("argv".into(), json!(argv));
    receipt.insert("cargo_verbosity".into(), json!("normal"));
    receipt.insert("recipe_environment".into(), Value::Object(expected));
    receipt.insert("build_adapter".into(), adapter.clone());
    receipt.insert("recipe_rustflags".into(), json!(recipe_flags));
    receipt.insert("added_rustflags".into(), json!(added));
    let effective = if added.is_empty() {
        recipe_flags.clone()
    } else {
        format!("{recipe_flags} {added}")
    };
    receipt.insert("effective_rustflags".into(), json!(effective));
    if rustc.is_some() {
        receipt.insert("rustc_sha256".into(), plan["rustc_sha256"].clone());
    }
    receipt.extend(identity.as_object().unwrap().clone());
    if let Some(mapping) = mapping {
        receipt.insert("map_compiler".into(), mapping.clone());
    }
    receipt.insert("static_pie_linker_sha256".into(), json!(linker_sha));
    receipt.insert("wrapper_sha256".into(), json!(wrapper_sha256));
    Ok(Some(Value::Object(receipt)))
}

fn own_sha256() -> Result<String> {
    util::sha256_file(&std::env::current_exe()?)
}

/// Replaces this process; returns only on failure.
fn exec(program: &str, args: &[String], env: &Env) -> Result<i32> {
    let error = std::process::Command::new(program)
        .args(args)
        .env_clear()
        .envs(env)
        .exec();
    bail!("exec {program}: {error}")
}

pub fn pgo_cargo(argv: &[String]) -> Result<i32> {
    let mut env = util::current_env();
    let plan_path = env
        .get("DNSMASQ_PGO_BUILD_PLAN")
        .cloned()
        .ok_or_else(|| util::Error::new("DNSMASQ_PGO_BUILD_PLAN is not set"))?;
    let plan = util::read_json(Path::new(&plan_path))?;
    let mut executable = field(&plan, "cargo")?.to_owned();
    if let Some(mut receipt) = prepare(&plan, argv, &env, &own_sha256()?)? {
        executable = field(&receipt["build_adapter"], "path")?.to_owned();
        receipt["plan_sha256"] = json!(sha(&plan_path)?);
        util::write_json_new(Path::new(field(&plan, "receipt")?), &receipt)?;
        env.insert(
            "RUSTFLAGS".into(),
            field(&receipt, "effective_rustflags")?.to_owned(),
        );
        // Preserve normal recipe verbosity. Diagnostic -vv also changes
        // dependency --cap-lints from allow to warn.
        if plan.get("install_elf").is_some() {
            return compile_artifact(&plan, argv, &env);
        }
    }
    exec(&executable, argv, &env)
}

fn is_artifact(row: &Value, name: &str, kind: &str, manifest: &Path) -> bool {
    row["target"]["name"] == name
        && row["target"]["kind"] == json!([kind])
        && row["manifest_path"].as_str() == manifest.to_str()
}

/// Runs the adapter and installs the executable Cargo actually produced,
/// with a receipt of the product and platform-library artifacts.
pub fn compile_artifact(plan: &Value, argv: &[String], env: &Env) -> Result<i32> {
    let cargo = field(plan, "cargo")?;
    let version = util::output(&[cargo.to_owned(), "-V".into()], None, Some(env))?
        .trim()
        .to_owned();
    ensure!(
        version.contains("huacnlee/cargo"),
        "build requires huacnlee/cargo"
    );
    let dest = PathBuf::from(field(plan, "install_elf")?);
    let receipt = PathBuf::from(field(plan, "artifact_receipt")?);
    std::fs::create_dir_all(dest.parent().unwrap())?;
    let build = Path::new(field(plan, "build_dir")?).join("dnsmasq");
    let mut command = vec![field(&plan["build_adapter"], "path")?.to_owned()];
    command.extend(argv.iter().cloned());
    command.push("--message-format=json-render-diagnostics".into());
    let mut raw = std::fs::File::create_new(receipt.with_extension("jsonl"))?;
    let mut child = util::command(&command, None, Some(env))
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| util::Error::new(format!("{}: {error}", command[0])))?;
    let (mut product, mut platform) = (Vec::new(), Vec::new());
    let mut stdout = std::io::stdout();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line? + "\n";
        raw.write_all(line.as_bytes())?;
        let Ok(row) = serde_json::from_str::<Value>(&line) else {
            stdout.write_all(line.as_bytes())?;
            continue;
        };
        match row["reason"].as_str() {
            Some("compiler-message") => {
                let rendered = row["message"]["rendered"].as_str().unwrap_or(&line);
                stdout.write_all(rendered.as_bytes())?;
            }
            Some("compiler-artifact") => {
                if is_artifact(&row, "dnsmasq-rs", "bin", &build.join("Cargo.toml")) {
                    product.push(row);
                } else if is_artifact(
                    &row,
                    "dnsmasq_platform",
                    "lib",
                    &build.join("platform/Cargo.toml"),
                ) {
                    platform.push(row);
                }
            }
            _ => {}
        }
    }
    let status = util::exit_code(child.wait()?);
    if status != 0 {
        return Ok(status);
    }
    ensure!(
        product.len() == 1
            && platform.len() == 1
            && product[0]["executable"].is_string()
            && product[0]["fresh"].is_boolean()
            && platform[0]["fresh"].is_boolean(),
        "expected one Cargo executable and platform library for the prepared source"
    );
    let elf = PathBuf::from(field(&product[0], "executable")?);
    ensure!(
        elf.is_absolute() && elf.is_file(),
        "Cargo executable is missing or has a relative path"
    );
    let libraries: Vec<PathBuf> = platform[0]["filenames"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| name.ends_with(".rlib"))
        .map(PathBuf::from)
        .collect();
    ensure!(
        !libraries.is_empty()
            && libraries
                .iter()
                .all(|path| path.is_absolute() && path.is_file()),
        "Cargo platform library output is missing or has a relative path"
    );
    util::copy2(&elf, &dest)?;
    let mut rlibs = Vec::new();
    for path in &libraries {
        rlibs.push(
            json!({"path": util::display(path), "bytes": std::fs::metadata(path)?.len(),
                          "sha256": util::sha256_file(path)?}),
        );
    }
    util::write_json_new(
        &receipt,
        &json!({"cargo_version": version, "argv": command, "compiler_artifact": product[0],
                "platform_artifact": platform[0], "platform_rlibs": rlibs,
                "installed_elf": util::display(&dest), "sha256": util::sha256_file(&dest)?}),
    )?;
    Ok(0)
}

/// The SDK compiler invocation, with a link map for the static PIE link.
pub fn map_command(args: &[String], env: &Env) -> Result<Vec<String>> {
    let cc = env.get("PERF_SDK_CC").map(String::as_str).unwrap_or("");
    ensure!(
        cc.starts_with('/') && Path::new(cc).is_file(),
        "expected actual SDK compiler"
    );
    let mut command = vec![cc.to_owned()];
    command.extend(args.iter().cloned());
    if args.iter().any(|arg| arg == "-static-pie") {
        let output = env.get("PERF_LINK_MAP").map(String::as_str).unwrap_or("");
        ensure!(
            output.starts_with('/')
                && Path::new(output)
                    .components()
                    .any(|c| c.as_os_str() == "private"),
            "linker map must be a private absolute output path"
        );
        command.push(format!("-Wl,-Map={output}"));
    }
    Ok(command)
}

pub fn map_cc(args: &[String]) -> Result<i32> {
    let env = util::current_env();
    let command = map_command(args, &env)?;
    exec(&command[0], &command[1..], &env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::{strings, TempDir};
    use std::fs;

    struct Fixture {
        _temp: TempDir,
        root: std::path::PathBuf,
        profile: String,
        linker: String,
        env: Env,
        plan: Value,
        argv: Vec<String>,
    }

    fn fixture() -> Fixture {
        let temp = TempDir::new("pgo");
        let root = fs::canonicalize(temp.path()).unwrap();
        let profile = root.join("profile.profdata");
        fs::write(&profile, "frozen synthetic profile").unwrap();
        let linker = root.join("linker.sh");
        fs::write(&linker, "unchanged static PIE linker").unwrap();
        let adapter = root.join("cargo-adapter");
        fs::write(&adapter, "verified adapter").unwrap();
        let (profile, linker) = (util::display(&profile), util::display(&linker));
        let env: Env = [
            ("RUSTUP_TOOLCHAIN", "1.100.0"),
            ("CARGO_BUILD_TARGET", "aarch64-unknown-linux-musl"),
            ("CARGO_PROFILE_RELEASE_PANIC", "abort"),
            ("RUSTFLAGS", "-Cforce-unwind-tables=no"),
            (
                "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER",
                linker.as_str(),
            ),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
        let plan = json!({"build_dir": util::display(&root), "profile": profile,
                          "build_adapter": {"path": util::display(&adapter), "sha256": sha(&util::display(&adapter)).unwrap()},
                          "profile_sha256": sha(&profile).unwrap(), "profile_bytes": 24,
                          "static_pie_linker_sha256": sha(&linker).unwrap(), "recipe_environment": env});
        let argv = strings([
            "build",
            "--release",
            "--frozen",
            "--manifest-path",
            &util::display(&root.join("dnsmasq/Cargo.toml")),
            "--bin",
            "dnsmasq-rs",
        ]);
        Fixture {
            _temp: temp,
            root,
            profile,
            linker,
            env,
            plan,
            argv,
        }
    }

    #[test]
    fn recipe_receives_one_exact_profile_use_suffix() {
        let f = fixture();
        let result = prepare(&f.plan, &f.argv, &f.env, "w").unwrap().unwrap();
        assert_eq!(
            result["effective_rustflags"],
            format!(
                "-Cforce-unwind-tables=no -Cprofile-use={} -Cllvm-args=-pgo-warn-missing-function",
                f.profile
            )
        );
        assert_eq!(result["mode"], "use");
        assert_eq!(result["wrapper_sha256"], "w");
        let keys: Vec<&str> = result
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "mode",
                "argv",
                "cargo_verbosity",
                "recipe_environment",
                "build_adapter",
                "recipe_rustflags",
                "added_rustflags",
                "effective_rustflags",
                "profile_sha256",
                "profile_bytes",
                "static_pie_linker_sha256",
                "wrapper_sha256"
            ]
        );
        for probe in ["--version", "-V"] {
            assert!(prepare(&f.plan, &strings([probe]), &f.env, "w")
                .unwrap()
                .is_none());
        }
    }

    #[test]
    fn missing_or_changed_build_adapter_is_rejected() {
        let f = fixture();
        for identity in [
            Value::Null,
            json!({"path": f.plan["build_adapter"]["path"], "sha256": "0".repeat(64)}),
        ] {
            let mut plan = f.plan.clone();
            plan["build_adapter"] = identity;
            let error = prepare(&plan, &f.argv, &f.env, "w").unwrap_err();
            assert!(error.to_string().contains("Cargo build adapter"), "{error}");
        }
    }

    #[test]
    fn wrong_profile_linker_argv_and_codegen_overrides_are_rejected() {
        let f = fixture();
        for (name, value) in [
            ("LLVM_PROFILE_FILE", "raw"),
            ("CARGO_PROFILE_RELEASE_OPT_LEVEL", "2"),
            ("RUSTC_WRAPPER", "other"),
            ("RUSTFLAGS", "-Cprofile-generate=/tmp/profile"),
        ] {
            let mut env = f.env.clone();
            env.insert(name.into(), value.into());
            assert!(prepare(&f.plan, &f.argv, &env, "w").is_err(), "{name}");
        }
        let mut env = f.env.clone();
        env.insert("RUSTC_WRAPPER".into(), String::new());
        assert!(
            prepare(&f.plan, &f.argv, &env, "w").is_ok(),
            "empty overrides are ignored"
        );
        let mut argv = f.argv.clone();
        argv.extend(strings(["--features", "m6b-diagnostics"]));
        assert!(prepare(&f.plan, &argv, &f.env, "w").is_err());
        fs::write(&f.profile, "changed").unwrap();
        assert!(prepare(&f.plan, &f.argv, &f.env, "w").is_err());
        fs::write(&f.profile, "frozen synthetic profile").unwrap();
        fs::write(&f.linker, "changed").unwrap();
        assert!(prepare(&f.plan, &f.argv, &f.env, "w").is_err());
    }

    #[test]
    fn plain_mode_adds_nothing_and_binds_resolved_rustc() {
        let f = fixture();
        let rustc = f.root.join("rustc");
        fs::write(&rustc, "resolved compiler").unwrap();
        let rustc = util::display(&rustc);
        let mut plan = f.plan.clone();
        plan["mode"] = json!("plain");
        plan["rustc_sha256"] = json!(sha(&rustc).unwrap());
        let mut env = f.env.clone();
        env.insert("RUSTC".into(), rustc.clone());
        plan["recipe_environment"] = json!(env);
        let result = prepare(&plan, &f.argv, &env, "w").unwrap().unwrap();
        assert_eq!(result["effective_rustflags"], "-Cforce-unwind-tables=no");
        assert_eq!(result["added_rustflags"], "");
        assert_eq!(result["rustc_sha256"], plan["rustc_sha256"]);
        assert!(result.get("profile_sha256").is_none());
        fs::write(&rustc, "other compiler").unwrap();
        assert!(prepare(&plan, &f.argv, &env, "w")
            .unwrap_err()
            .to_string()
            .contains("resolved RUSTC"));
        let mut legacy = f.argv.clone();
        legacy.extend(strings(["--target-dir", "/tmp/target"]));
        assert!(prepare(&f.plan, &legacy, &f.env, "w").is_err());
    }

    #[test]
    fn generate_has_no_profile_input() {
        let f = fixture();
        let mut plan = f.plan.clone();
        for key in ["profile", "profile_sha256", "profile_bytes"] {
            plan.as_object_mut().unwrap().remove(key);
        }
        plan["mode"] = json!("generate");
        plan["profile_output_dir"] = json!("/tmp/dnsmasq-ci-pgo");
        let result = prepare(&plan, &f.argv, &f.env, "w").unwrap().unwrap();
        assert_eq!(
            result["added_rustflags"],
            "-Cprofile-generate=/tmp/dnsmasq-ci-pgo"
        );
        assert!(result.get("profile_sha256").is_none());
        let mut consuming = plan.clone();
        consuming["profile_sha256"] = json!("e".repeat(64));
        assert!(prepare(&consuming, &f.argv, &f.env, "w")
            .unwrap_err()
            .to_string()
            .contains("must not consume"));
        plan["mode"] = json!("other");
        assert!(prepare(&plan, &f.argv, &f.env, "w")
            .unwrap_err()
            .to_string()
            .contains("unknown PGO"));
    }

    #[test]
    fn map_wrapper_changes_only_static_pie_link_and_has_frozen_identity() {
        let f = fixture();
        let output = util::display(&f.root.join("private/link.map"));
        let env: Env = [
            ("PERF_SDK_CC".to_owned(), f.linker.clone()),
            ("PERF_LINK_MAP".to_owned(), output.clone()),
        ]
        .into();
        assert_eq!(
            map_command(&strings(["--version"]), &env).unwrap(),
            [f.linker.clone(), "--version".into()]
        );
        assert_eq!(
            map_command(&strings(["-static-pie", "object.o"]), &env).unwrap(),
            [
                f.linker.clone(),
                "-static-pie".into(),
                "object.o".into(),
                format!("-Wl,-Map={output}")
            ]
        );
        let mut relative = env.clone();
        relative.insert("PERF_LINK_MAP".into(), "relative.map".into());
        assert!(map_command(&strings(["-static-pie"]), &relative)
            .unwrap_err()
            .to_string()
            .contains("private absolute"));
        let shim = util::display(&f.root.join("map-cc"));
        fs::write(&shim, "frozen map wrapper").unwrap();
        let mut recipe = f.env.clone();
        recipe.extend(env.clone());
        recipe.insert("DNSMASQ_STATIC_PIE_CC".into(), shim.clone());
        let mapping = json!({"wrapper": shim, "wrapper_sha256": sha(&shim).unwrap(), "sdk_cc": f.linker,
                             "sdk_cc_sha256": sha(&f.linker).unwrap(), "output_path": output});
        let mut plan = f.plan.clone();
        plan["map_compiler"] = mapping.clone();
        plan["recipe_environment"] = json!(recipe);
        let receipt = prepare(&plan, &f.argv, &recipe, "w").unwrap().unwrap();
        assert_eq!(receipt["map_compiler"], mapping);
        assert_eq!(receipt["recipe_rustflags"], "-Cforce-unwind-tables=no");
        fs::write(&shim, "changed map wrapper").unwrap();
        assert!(prepare(&plan, &f.argv, &recipe, "w")
            .unwrap_err()
            .to_string()
            .contains("wrapper or SDK compiler identity"));
    }
}
