//! Linux Rust gates (`make test/check-rust/fmt-check/build`).
//!
//! Crates compile as the calling user; only already-built test executables
//! of privileged suites cross the sudo boundary, through `run-test`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::util::{self, bail, ensure, strings, Args, Env, Result};

const COMPONENTS: &[&str] = &[
    "platform",
    "ubus",
    "uci",
    "reload-config",
    "init",
    "fstools",
    "udhcpc",
    "entropy",
    "system",
    "logd",
    "httpd",
    "luci",
    "luci/browser",
    "uclient",
    "uclient/shared",
    "fw4",
    "fwtool",
    "rpcd",
    "ubusd",
    "netifd",
    "procd",
    "ujail",
    "dnsmasq/platform",
    "dnsmasq",
    "odhcpd",
    "odhcp6c",
];
/// Business roots, even when a platform binary adapter invokes them. Forbid
/// is deliberately stronger than deny: no descendant may opt out.
const BUSINESS_ROOTS: &[&str] = &[
    "dnsmasq/src/lib.rs",
    "dnsmasq/src/main.rs",
    "fw4/src/lib.rs",
    "luci/src/main.rs",
    "luci/browser/src/lib.rs",
    "fwtool/src/lib.rs",
    "udhcpc/src/main.rs",
    "procd/src/main.rs",
    "ujail/src/lib.rs",
    "reload-config/src/main.rs",
    "init/src/main.rs",
    "fstools/src/lib.rs",
    "fstools/src/main.rs",
    "rpcd/src/main.rs",
    "ubusd/src/main.rs",
    "ubus/src/lib.rs",
    "uci/src/lib.rs",
    "uci/src/cli.rs",
    "httpd/src/main.rs",
    "uclient/src/lib.rs",
    "logd/src/main.rs",
    "netifd/src/lib.rs",
    "netifd/src/main.rs",
    "odhcp6c/src/main.rs",
    "entropy/src/lib.rs",
    "system/src/main.rs",
];
// These require external inputs or measure timing. Everything else ignored by
// dnsmasq must actually run in a private namespace, even after a module rename.
const DNS_EXTERNAL: &[&str] = &[
    "config::dns::tests::dns_config_acceptance_matches_c",
    "config::loader::tests::cli_include_acceptance_matches_c",
    "config::records::tests::local_record_acceptance_matches_c",
    "config::tests::scalar_config_acceptance_matches_c",
    "dns::cache::reverse_transfer_tests::exact_c_reverse_transfer_probe",
    "dns::cache::transfer_tests::exact_c_transfer_probe",
    "dns::daemon::cache_tests::exact_c_oracle_driver",
    "dns::daemon::lease_cache_tests::exact_c_lease_cache_driver",
    "dns::daemon::stale_tests::exact_c_stale_driver",
    "dns::resilience_integration_tests::ab_tcp_blackhole_measurement",
    "dns::resilience_integration_tests::ab_udp_loss_measurement",
];

fn linux_only() -> Result<()> {
    ensure!(
        util::is_linux(),
        "Rust gates require Linux; use ssh oracle or CI, not a Mac build"
    );
    Ok(())
}

/// Rejects weakening a business root before a compiler can hide the change.
fn verify_business_boundaries(root: &Path, roots: &[&str]) -> Result<()> {
    for relative in roots {
        let source = util::read_text(&root.join("components").join(relative))?;
        ensure!(
            source.lines().map(str::trim).find(|line| {
                !line.is_empty()
                    && !line.starts_with("//")
                    && !matches!(
                        *line,
                        "#![deny(clippy::undocumented_unsafe_blocks)]"
                            | "#![deny(unsafe_op_in_unsafe_fn)]"
                            | "#![cfg_attr(target_os = \"linux\", deny(warnings))]"
                    )
            }) == Some("#![forbid(unsafe_code)]"),
            "business root must retain #![forbid(unsafe_code)]: {relative}"
        );
    }
    Ok(())
}

/// Cargo runner: only the already-built ELF crosses the sudo boundary.
fn run_test(arguments: &[String]) -> Result<i32> {
    linux_only()?;
    ensure!(
        arguments
            .first()
            .is_some_and(|exe| Path::new(exe).is_file()),
        "Cargo runner requires a built test executable"
    );
    let temporary = util::TempDir::try_new("owrt-rust-test")?.keep();
    let mut command = strings(["sudo", "-n", "env"]);
    command.push(format!("TMPDIR={}", temporary.display()));
    command.push("sh".into());
    command.push(util::display(
        &util::repo().join("tools/dnsmasq/run_isolated.sh"),
    ));
    command.extend(arguments.iter().cloned());
    let status = util::command(&command, Some(&util::repo()), None).status();
    // Tests can create root-owned mode-0700 fixtures. The parent owns this
    // freshly generated directory; never clean caller-supplied paths here.
    util::run_checked(
        &strings(["sudo", "-n", "rm", "-rf", "--", &util::display(&temporary)]),
        None,
        None,
    )?;
    Ok(util::exit_code(status?))
}

/// `(has [features], runs doctests)` for a crate manifest.
fn configuration(manifest: &Path) -> Result<(bool, bool)> {
    let spec: toml::Value = toml::from_str(&util::read_text(manifest)?)?;
    let library = spec.get("lib");
    let path = library
        .and_then(|lib| lib.get("path"))
        .and_then(toml::Value::as_str)
        .unwrap_or("src/lib.rs");
    let docs = manifest.parent().unwrap().join(path).is_file()
        && library
            .and_then(|lib| lib.get("doctest"))
            .and_then(toml::Value::as_bool)
            != Some(false);
    Ok((spec.get("features").is_some(), docs))
}

fn runner_config(host: &str) -> Vec<String> {
    let this = util::display(&std::env::current_exe().unwrap_or_default());
    runner_argument(host, &[&this, "rust-check", "run-test"])
}

fn runner_argument(host: &str, runner: &[&str]) -> Vec<String> {
    // A TOML array preserves spaces in the checkout path; no shell evaluation.
    vec![
        "--config".into(),
        format!(
            "target.{host}.runner={}",
            util::line_json(&serde_json::json!(runner))
        ),
    ]
}

fn commands(mode: &str, manifest: &Path, host: &str) -> Result<Vec<(String, Vec<String>)>> {
    let (features, docs) = configuration(manifest)?;
    let manifest_text = util::display(manifest);
    let base = strings([
        "--locked",
        "--manifest-path",
        &manifest_text,
        "--target",
        host,
    ]);
    let mut feature_sets: Vec<(Vec<String>, &str)> = vec![(vec![], "default")];
    if features {
        feature_sets.push((strings(["--all-features"]), "all-features"));
    }
    let isolated = matches!(
        manifest
            .parent()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str()),
        Some("dnsmasq" | "procd")
    );
    let runner = if isolated {
        runner_config(host)
    } else {
        vec![]
    };
    let cargo = |verb: &str, rest: &[Vec<String>]| -> Vec<String> {
        let mut command = strings(["cargo", verb]);
        for part in rest {
            command.extend(part.iter().cloned());
        }
        command
    };
    let mut rows = Vec::new();
    match mode {
        "fmt-check" => rows.push((
            "fmt".into(),
            strings(["cargo", "fmt", "--manifest-path", &manifest_text, "--check"]),
        )),
        "build" => rows.push((
            "build".into(),
            cargo("build", &[base.clone(), strings(["--release"])]),
        )),
        "check" => {
            for (flags, label) in &feature_sets {
                rows.push((
                    format!("check-{label}"),
                    cargo(
                        "check",
                        &[base.clone(), flags.clone(), strings(["--all-targets"])],
                    ),
                ));
                rows.push((
                    format!("clippy-{label}"),
                    cargo(
                        "clippy",
                        &[
                            base.clone(),
                            flags.clone(),
                            strings(["--all-targets", "--", "-D", "warnings"]),
                        ],
                    ),
                ));
            }
        }
        "test" => {
            // --tests takes the targets whose tests are enabled, so netifd's
            // library does not repeat its binary. Examples that include a
            // component's sources by path would repeat its tests. Select
            // examples with their own cases and compile all in check mode.
            let mut selections = vec![(strings(["--tests"]), "test")];
            if manifest.ends_with("luci/Cargo.toml") {
                selections.push((strings(["--example", "stage"]), "example"));
            }
            if manifest.ends_with("ubusd/Cargo.toml") {
                selections.push((strings(["--example", "fuzz"]), "example"));
            }
            if manifest.ends_with("benchmark/Cargo.toml") {
                selections.push((strings(["--example", "netifd_renewal_cpu"]), "example"));
            }
            if manifest.ends_with("init/Cargo.toml") {
                selections.push((strings(["--example", "monitor"]), "example"));
            }
            for (flags, label) in &feature_sets {
                for (selection, step) in &selections {
                    rows.push((
                        format!("{step}-{label}"),
                        cargo(
                            "test",
                            &[
                                base.clone(),
                                flags.clone(),
                                runner.clone(),
                                selection.clone(),
                                strings(["--", "--test-threads=1"]),
                            ],
                        ),
                    ));
                }
            }
            if docs {
                let flags = if features {
                    strings(["--all-features"])
                } else {
                    vec![]
                };
                rows.push((
                    "doc".into(),
                    cargo("test", &[base.clone(), flags, strings(["--doc"])]),
                ));
            }
        }
        other => bail!("unknown Rust gate mode: {other}"),
    }
    Ok(rows)
}

/// Runs one gate step with all output in `log`.
pub type Executor<'a> = dyn FnMut(&[String], &Path, &Env) -> Result<()> + 'a;

fn execute(command: &[String], log: &Path, env: &Env) -> Result<()> {
    if command[0] == "cargo" {
        let version = util::output(&strings(["cargo", "-V"]), None, Some(env))?;
        ensure!(
            version.contains("huacnlee/cargo"),
            "Rust gates require huacnlee/cargo: {}",
            version.trim()
        );
    }
    println!("+ {}", command.join(" "));
    std::fs::create_dir_all(log.parent().unwrap())?;
    let start = std::time::Instant::now();
    let code = util::run_to_log(command, log, Some(&util::repo()), Some(env))?;
    println!(
        "{}: {:.2}s (exit {code})",
        log.display(),
        start.elapsed().as_secs_f64()
    );
    if code != 0 {
        let text = util::read_lossy(log)?;
        let lines = util::splitlines(&text);
        eprintln!("{}", lines[lines.len().saturating_sub(60)..].join("\n"));
        bail!("command {:?} exited {code}", command);
    }
    Ok(())
}

/// Read the pinned libtest output, including counts. An exit code of zero
/// alone is also what libtest reports when a filter matches no tests.
fn test_evidence(log: &Path) -> Result<BTreeSet<String>> {
    let text = util::read_text(log)?;
    let mut passed = 0usize;
    let mut ignored = BTreeSet::new();
    let mut count = 0usize;
    for line in text.lines() {
        if let Some(summary) = line.strip_prefix("test result: ok. ") {
            let (ok, rest) = summary
                .split_once(" passed; 0 failed; ")
                .ok_or_else(|| util::Error::new(line))?;
            passed += ok.parse::<usize>()?;
            count += rest
                .split_once(" ignored;")
                .ok_or_else(|| util::Error::new(line))?
                .0
                .parse::<usize>()?;
        } else if let Some((name, _)) = line
            .strip_prefix("test ")
            .and_then(|line| line.split_once(" ... ignored"))
        {
            ignored.insert(name.to_owned());
        }
    }
    ensure!(
        passed > 0 && count == ignored.len(),
        "missing tests or inconsistent ignored results in {}",
        log.display()
    );
    Ok(ignored)
}

fn verify_private(log: &Path, expected: &BTreeSet<String>) -> Result<()> {
    let text = util::read_text(log)?;
    let actual: BTreeSet<_> = text
        .lines()
        .filter_map(|line| {
            line.strip_prefix("test ")?
                .strip_suffix(" ... ok")
                .map(str::to_owned)
        })
        .collect();
    ensure!(
        !expected.is_empty() && &actual == expected,
        "{}: expected private tests {expected:?}, ran {actual:?}",
        log.display()
    );
    Ok(())
}

fn verify_suite(name: &str, step: &str, log: &Path) -> Result<()> {
    let mut ignored = test_evidence(log)?;
    if name == "components-netifd" && step == "test-all-features" {
        // Firmware inputs are not in the repository. tools/wireless/check.py
        // runs this exact comparator and requires one passing receipt.
        ensure!(
            ignored.remove("wifi::tests::oracle"),
            "missing external wireless oracle"
        );
    }
    if name == "components-ujail" && matches!(step, "test-default" | "test-all-features") {
        // Only the pinned release ELF comparator needs a private input root.
        // tools/ujail/verify.py requires all 173 comparisons to run and pass.
        ensure!(
            ignored.remove("elf::tests::release_dependencies"),
            "missing ujail external reference test: {step}"
        );
    }
    if name == "components-odhcp6c" && matches!(step, "test-default" | "test-all-features") {
        // This comparator consumes hash-pinned upstream archives. The
        // standalone verifier runs the exact test and checks its output.
        // Require it to be listed; leave every other ignored name to the
        // usual rejection path below.
        ensure!(
            ignored.remove("client::oracle::offline_reference"),
            "missing odhcp6c external reference test: {step}"
        );
    }
    if name == "components-luci" && matches!(step, "test-default" | "test-all-features") {
        // An exporter, not a comparison: tools/luci-homelab/graph_lab.py needs
        // LUCI_GRAPH_LAB to name the directory that receives its pages.
        ensure!(
            ignored.remove("graph::tests::export_browser_cases"),
            "missing luci graph page exporter: {step}"
        );
    }
    if !matches!(name, "components-dnsmasq" | "components-odhcpd") {
        for case in ignored {
            ensure!(
                // The applet tests need hash-pinned roots and SDK binaries.
                // tools/{wan-events/run,wireless/check}.py require positive
                // receipts for the exact names before claiming success.
                name == "tools-owrt-tools"
                    && matches!(
                        case.as_str(),
                        "native_image::tests::substitution_on_a_stock_rootfs"
                            | "native_image::wan::tests::pinned_release_pair"
                            | "native_image::wan::tests::pinned_wireless_applet"
                    ),
                "unclassified ignored test: {name}: {case}"
            );
        }
    }
    if step == "test-all-features" {
        let markers: &[&str] = match name {
            "components-procd" => &["process ownership tests: 7 passed; threads=1"],
            "components-dnsmasq" => &[
                "process owner tests: 7 passed",
                "process test: registration::child_hook_is_severed_and_parent_hook_preserved",
            ],
            _ => &[],
        };
        let text = util::read_text(log)?;
        for marker in markers {
            ensure!(
                text.lines().any(|line| line == *marker),
                "missing process suite evidence in {}: {marker}",
                log.display()
            );
        }
    }
    Ok(())
}

fn namespace_tests(
    manifest: &Path,
    host: &str,
    output: &Path,
    env: &Env,
    exec: &mut Executor,
) -> Result<()> {
    let mut pending = test_evidence(&output.join("components-dnsmasq-test-all-features.log"))?;
    ensure!(
        pending == test_evidence(&output.join("components-dnsmasq-test-default.log"))?,
        "dnsmasq ignored tests differ by feature set"
    );
    // Run each ignored namespace case in its own new namespace: some cases
    // deliberately leave loopback aliases or process limits changed.
    for (target, label) in [
        (strings(["--lib"]), "lib"),
        (strings(["--bin", "dnsmasq-rs"]), "bin"),
    ] {
        let mut base = strings([
            "cargo",
            "test",
            "--locked",
            "--manifest-path",
            &util::display(manifest),
            "--target",
            host,
            "--all-features",
        ]);
        base.extend(runner_config(host));
        base.extend(target);
        let listing = output.join(format!("dnsmasq-ignored-{label}.log"));
        let mut list = base.clone();
        list.extend(strings(["--", "--ignored", "--list"]));
        exec(&list, &listing, env)?;
        let text = util::read_text(&listing)?;
        let names = text.lines().filter_map(|line| line.strip_suffix(": test"));
        for (index, name) in names.enumerate() {
            ensure!(
                pending.remove(name),
                "unexpected or duplicate ignored test: {name}"
            );
            if DNS_EXTERNAL.contains(&name) {
                println!("requires external inputs or benchmark: {name}");
                continue;
            }
            let mut command = base.clone();
            command.push(name.into());
            command.extend(strings(["--", "--exact", "--ignored", "--test-threads=1"]));
            let log = output.join(format!("dnsmasq-namespace-{label}-{index}.log"));
            exec(&command, &log, env)?;
            verify_private(&log, &BTreeSet::from([name.to_owned()]))?;
        }
    }
    ensure!(
        pending.is_empty(),
        "undiscovered dnsmasq ignored tests: {pending:?}"
    );
    Ok(())
}

/// Runs odhcpd's ignored tests: they need a private network namespace and an
/// ubusd they can stop and start again. ubusd-rs serves as that bus; the C
/// differentials hold it to the stock one.
fn odhcpd_private_tests(
    manifest: &Path,
    host: &str,
    output: &Path,
    env: &Env,
    exec: &mut Executor,
) -> Result<()> {
    let root = util::repo();
    let build = output.join("odhcpd-private-ubusd.log");
    let ubusd = util::display(&root.join("components/ubusd/Cargo.toml"));
    exec(
        &strings([
            "cargo",
            "build",
            "--locked",
            "--manifest-path",
            &ubusd,
            "--target",
            host,
            "--bin",
            "ubusd-rs",
            "--message-format=json",
        ]),
        &build,
        env,
    )?;
    let log = util::read_lossy(&build)?;
    let executable = log
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|message| Some(message.get("executable")?.as_str()?.to_owned()))
        .ok_or_else(|| util::Error::new("cargo named no ubusd-rs executable"))?;
    let script = util::display(&root.join("tools/odhcpd_private_tests.sh"));
    let mut command = strings([
        "cargo",
        "test",
        "--locked",
        "--manifest-path",
        &util::display(manifest),
        "--target",
        host,
        "--lib",
    ]);
    command.extend(runner_argument(
        host,
        &["sudo", "-n", "sh", &script, &executable],
    ));
    command.extend(strings(["--", "--ignored", "--test-threads=1"]));
    let log = output.join("odhcpd-private.log");
    exec(&command, &log, env)?;
    verify_private(
        &log,
        &test_evidence(&output.join("components-odhcpd-test-default.log"))?,
    )
}

/// Runs every step for `mode`, returning the summary lines it printed.
fn gates(
    mode: &str,
    benchmark: bool,
    output: &Path,
    host: &str,
    serial_tests: bool,
    exec: &mut Executor,
) -> Result<Vec<String>> {
    let root = util::repo();
    let mut env = util::current_env();
    env.insert("CARGO_INCREMENTAL".into(), "0".into());
    for key in ["RUSTFLAGS", "RUSTDOCFLAGS"] {
        let flags = format!("{} -Dwarnings", env.get(key).map_or("", String::as_str));
        env.insert(key.into(), flags.trim().to_owned());
    }
    let flags = format!(
        "{} -Dnever-type-fallback-flowing-into-unsafe",
        env["RUSTFLAGS"]
    );
    env.insert("RUSTFLAGS".into(), flags);
    let mut manifests: Vec<PathBuf> = if benchmark {
        vec![root.join("tools/benchmark/Cargo.toml")]
    } else {
        let mut crates: Vec<PathBuf> = COMPONENTS
            .iter()
            .map(|name| root.join("components").join(name).join("Cargo.toml"))
            .collect();
        // The host tooling gets the same test, Clippy and format gates.
        crates.push(root.join("tools/owrt-tools/Cargo.toml"));
        crates
    };
    if mode == "fmt-check" && !benchmark {
        manifests.push(root.join("tools/benchmark/Cargo.toml"));
    }
    let run = |manifest: &Path, exec: &mut Executor| -> Result<()> {
        let parent = manifest.parent().unwrap();
        let name = if benchmark {
            "benchmark".to_owned()
        } else {
            util::display(parent.strip_prefix(&root).unwrap_or(parent)).replace('/', "-")
        };
        for (step, command) in commands(mode, manifest, host)? {
            let log = output.join(format!("{name}-{step}.log"));
            exec(&command, &log, &env)?;
            if step.starts_with("test-") || step.starts_with("example-") {
                verify_suite(&name, &step, &log)?;
            }
        }
        if mode == "test" && parent == root.join("components/dnsmasq") {
            namespace_tests(manifest, host, output, &env, exec)?;
        }
        if mode == "test" && parent == root.join("components/odhcpd") {
            odhcpd_private_tests(manifest, host, output, &env, exec)?;
        }
        Ok(())
    };
    // Only the two suites with their own network, mount and PID namespaces
    // overlap the serial lane. Join both before returning, even on failure.
    std::thread::scope(|scope| -> Result<()> {
        let mut private = Vec::new();
        let (isolated, serial): (Vec<_>, Vec<_>) = manifests.iter().partition(|path| {
            !serial_tests
                && mode == "test"
                && (path.ends_with("components/procd/Cargo.toml")
                    || path.ends_with("components/dnsmasq/Cargo.toml"))
        });
        for manifest in isolated {
            private.push(scope.spawn(move || run(manifest, &mut execute)));
        }
        for manifest in serial {
            run(manifest, exec)?;
        }
        for task in private {
            task.join().expect("isolated test worker panicked")?;
        }
        Ok(())
    })?;
    let mut summary = Vec::new();
    if !benchmark && matches!(mode, "check" | "fmt-check") {
        // Fuzz targets are standalone binaries, not libtest targets. Keep
        // their API/format checks separate from the component test gates.
        let fuzz = util::display(&root.join("components/dnsmasq/fuzz/Cargo.toml"));
        let command = if mode == "check" {
            strings([
                "cargo",
                "check",
                "--locked",
                "--manifest-path",
                &fuzz,
                "--target",
                host,
                "--bins",
            ])
        } else {
            strings(["cargo", "fmt", "--manifest-path", &fuzz, "--check"])
        };
        exec(
            &command,
            &output.join(format!("dnsmasq-fuzz-{mode}.log")),
            &env,
        )?;
        summary.push(format!("Rust fuzz {mode}: passed"));
    }
    summary.push(format!("Rust {mode}: passed ({} crates)", manifests.len()));
    Ok(summary)
}

pub fn main(raw: &[String]) -> Result<i32> {
    if raw.first().is_some_and(|arg| arg == "run-test") {
        return run_test(&raw[1..]);
    }
    let args = Args::parse(raw, &["--output"], &["--benchmark", "--serial"])?;
    let [mode] = args
        .exact(&["test|check|build|fmt-check"])?
        .try_into()
        .expect("one positional");
    ensure!(
        matches!(mode.as_str(), "test" | "check" | "build" | "fmt-check"),
        "unknown mode: {mode}"
    );
    linux_only()?;
    let root = util::repo();
    verify_business_boundaries(&root, BUSINESS_ROOTS)?;
    ensure!(
        util::euid() != 0,
        "run Rust gates as an ordinary user; only the test runner uses sudo"
    );
    ensure!(
        util::output(&strings(["sh", "-c", "command -v cargo"]), None, None).is_ok(),
        "cargo is required; CI installs the verified huacnlee/cargo release"
    );
    // Name the real compiler: the shared Cargo cache keys on RUSTC, and a
    // rustup proxy has one path for every toolchain.
    if std::env::var_os("RUSTC").is_none() {
        let rustc = util::output(&strings(["rustup", "which", "rustc"]), None, None)?;
        std::env::set_var("RUSTC", rustc.trim());
    }
    let version = util::output(&strings(["rustc", "-vV"]), None, None)?;
    let host = version
        .split("host: ")
        .nth(1)
        .and_then(|rest| rest.lines().next())
        .unwrap_or_default()
        .to_owned();
    let output = args
        .value("--output")
        .map_or_else(|| root.join("work/out/rust-host"), PathBuf::from);
    for line in gates(
        &mode,
        args.flag("--benchmark"),
        &output,
        &host,
        args.flag("--serial"),
        &mut execute,
    )? {
        println!("{line}");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    const HOST: &str = "x86_64-unknown-linux-gnu";

    fn recorded(mode: &str, benchmark: bool) -> (Vec<Vec<String>>, Vec<String>) {
        let mut commands = Vec::new();
        let summary = gates(
            mode,
            benchmark,
            Path::new("/unused"),
            HOST,
            true,
            &mut |command: &[String], _: &Path, _: &Env| {
                commands.push(command.to_vec());
                Ok(())
            },
        )
        .unwrap();
        (commands, summary)
    }

    #[test]
    fn business_boundary_rejects_deny_and_conditional_forbid() {
        let root = TempDir::new("boundary");
        let source = root.path().join("components/example/src/lib.rs");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "#![forbid(unsafe_code)]\npub fn safe() {}\n").unwrap();
        verify_business_boundaries(root.path(), &["example/src/lib.rs"]).unwrap();
        for weakened in [
            "#![deny(unsafe_code)]",
            "#![cfg_attr(test, forbid(unsafe_code))]",
            "// #![forbid(unsafe_code)]",
            "/*\n#![forbid(unsafe_code)]\n*/",
            "mod nested {\n#![forbid(unsafe_code)]\n}",
        ] {
            std::fs::write(&source, format!("{weakened}\n")).unwrap();
            let error =
                verify_business_boundaries(root.path(), &["example/src/lib.rs"]).unwrap_err();
            assert!(error.to_string().contains("must retain"));
        }
    }

    #[test]
    fn component_check_entry_also_checks_locked_fuzz_bins() {
        let (commands, summary) = recorded("check", false);
        let fuzz = util::display(&util::repo().join("components/dnsmasq/fuzz/Cargo.toml"));
        let fuzz_rows: Vec<_> = commands
            .iter()
            .filter(|command| command.contains(&fuzz))
            .collect();
        assert_eq!(
            fuzz_rows,
            [&strings([
                "cargo",
                "check",
                "--locked",
                "--manifest-path",
                &fuzz,
                "--target",
                HOST,
                "--bins"
            ])]
        );
        assert!(summary.contains(&format!(
            "Rust check: passed ({} crates)",
            COMPONENTS.len() + 1
        )));
        assert!(summary.contains(&"Rust fuzz check: passed".to_owned()));
    }

    #[test]
    fn fmt_entry_includes_fuzz_and_tools_but_benchmark_entries_stay_scoped() {
        let fuzz = util::display(&util::repo().join("components/dnsmasq/fuzz/Cargo.toml"));
        let (commands, summary) = recorded("fmt-check", false);
        assert!(commands.contains(&strings([
            "cargo",
            "fmt",
            "--manifest-path",
            &fuzz,
            "--check"
        ])));
        let tools = util::display(&util::repo().join("tools/owrt-tools/Cargo.toml"));
        assert!(commands.iter().any(|command| command.contains(&tools)));
        assert!(summary.contains(&"Rust fuzz fmt-check: passed".to_owned()));
        for mode in ["check", "fmt-check"] {
            let (commands, summary) = recorded(mode, true);
            assert!(!commands.is_empty());
            assert!(!commands.iter().any(|command| command.contains(&fuzz)));
            assert!(!summary.iter().any(|line| line.contains("Rust fuzz")));
        }
    }

    #[test]
    fn every_tracked_manifest_is_in_the_format_plan() {
        let paths = util::output(
            &strings(["git", "ls-files", "-z", "Cargo.toml", "*/Cargo.toml"]),
            Some(&util::repo()),
            None,
        )
        .unwrap();
        let actual: BTreeSet<_> = paths.split_terminator('\0').map(PathBuf::from).collect();
        let (plan, _) = recorded("fmt-check", false);
        let expected: BTreeSet<_> = plan
            .iter()
            .map(|args| {
                let path = &args[args
                    .iter()
                    .position(|arg| arg == "--manifest-path")
                    .unwrap()
                    + 1];
                Path::new(path)
                    .strip_prefix(util::repo())
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn dns_features_and_real_main_process_tests_keep_the_runner() {
        let manifest = util::repo().join("components/dnsmasq/Cargo.toml");
        let rows = commands("test", &manifest, HOST).unwrap();
        let tests: Vec<_> = rows
            .iter()
            .filter(|(label, _)| label.starts_with("test-"))
            .collect();
        assert_eq!(
            tests
                .iter()
                .map(|(label, _)| label.as_str())
                .collect::<Vec<_>>(),
            ["test-default", "test-all-features"]
        );
        for (_, command) in &tests {
            assert_eq!(command[0], "cargo");
            for flag in ["--locked", "--tests", "--test-threads=1"] {
                assert!(command.contains(&flag.to_owned()), "{flag}");
            }
            let config = &command[command.iter().position(|arg| arg == "--config").unwrap() + 1];
            let runner: serde_json::Value =
                serde_json::from_str(config.split_once('=').unwrap().1).unwrap();
            assert_eq!(runner.as_array().unwrap().last().unwrap(), "run-test");
        }
        assert!(tests[1].1.contains(&"--all-features".to_owned()));
    }

    #[test]
    fn examples_with_their_own_tests_are_selected() {
        let root = util::repo();
        for dir in COMPONENTS
            .iter()
            .map(|c| root.join("components").join(c))
            .chain([root.join("tools/benchmark"), root.join("tools/owrt-tools")])
        {
            let rows = commands("test", &dir.join("Cargo.toml"), HOST).unwrap();
            if !dir.join("examples").is_dir() {
                continue;
            }
            for file in util::walk_sorted(&dir.join("examples")).unwrap() {
                if !file.extension().is_some_and(|e| e == "rs") {
                    continue;
                }
                let own = util::read_text(&file).unwrap().contains("#[test]");
                let selected = rows.iter().any(|(_, command)| {
                    command.windows(2).any(|pair| {
                        pair[0] == "--example"
                            && pair[1] == file.file_stem().unwrap().to_string_lossy()
                    })
                });
                assert_eq!(own, selected, "{}", file.display());
            }
        }
    }

    #[test]
    fn odhcpd_private_tests_get_the_ubusd_cargo_built() {
        let output = TempDir::new("odhcpd-private");
        let mut executed = Vec::new();
        std::fs::write(
            output.path().join("components-odhcpd-test-default.log"),
            "test bus ... ignored\ntest result: ok. 1 passed; 0 failed; 1 ignored;",
        )
        .unwrap();
        let manifest = util::repo().join("components/odhcpd/Cargo.toml");
        odhcpd_private_tests(
            &manifest,
            HOST,
            output.path(),
            &Env::new(),
            &mut |command: &[String], log: &Path, _: &Env| {
                std::fs::write(
                    log,
                    "   Compiling\n{\"reason\":\"x\"}\n{\"executable\":\"/t/ubusd-rs\"}\n",
                )
                .unwrap();
                if command.contains(&"--ignored".into()) {
                    std::fs::write(log, "test bus ... ok\n").unwrap();
                }
                executed.push(command.to_vec());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(executed.len(), 2);
        let config = executed[1].iter().find(|arg| arg.starts_with("target."));
        assert!(config.unwrap().ends_with("\"/t/ubusd-rs\"]"));
        assert!(executed[1].contains(&"--ignored".to_owned()));
    }

    #[test]
    fn example_checks_compile_normal_profiler_programs() {
        let manifest = util::repo().join("components/rpcd/Cargo.toml");
        let rows: std::collections::BTreeMap<_, _> = commands("check", &manifest, HOST)
            .unwrap()
            .into_iter()
            .collect();
        assert!(rows["check-default"].contains(&"--all-targets".to_owned()));
        assert!(rows["clippy-default"].contains(&"--all-targets".to_owned()));
        assert_eq!(
            rows["clippy-default"][rows["clippy-default"].len() - 3..],
            strings(["--", "-D", "warnings"])
        );
    }

    #[test]
    fn explicit_business_library_path_keeps_doctest_gate() {
        let root = TempDir::new("doctest");
        std::fs::create_dir(root.path().join("src")).unwrap();
        std::fs::write(root.path().join("src/main.rs"), "#![forbid(unsafe_code)]\n").unwrap();
        let manifest = root.path().join("Cargo.toml");
        std::fs::write(
            &manifest,
            "[package]\nname=\"fixture\"\n[lib]\npath=\"src/main.rs\"\n",
        )
        .unwrap();
        assert_eq!(configuration(&manifest).unwrap(), (false, true));
        let rows: std::collections::BTreeMap<_, _> = commands("test", &manifest, HOST)
            .unwrap()
            .into_iter()
            .collect();
        assert!(rows["doc"].contains(&"--doc".to_owned()));
        std::fs::write(&manifest, "[package]\nname=\"fixture\"\n[lib]\npath=\"src/main.rs\"\ndoctest = false # intentional\n[features] # process suite\n").unwrap();
        assert_eq!(configuration(&manifest).unwrap(), (true, false));
    }

    #[test]
    fn namespace_discovery_keeps_platform_adapter_test_names() {
        let name = "daemon::moved::new_namespace_case";
        let output = TempDir::new("namespace");
        let mut executed = Vec::new();
        for mode in ["default", "all-features"] {
            let log = output
                .path()
                .join(format!("components-dnsmasq-test-{mode}.log"));
            let external = DNS_EXTERNAL[0];
            let cases = format!("test {name} ... ignored, isolated\ntest {external} ... ignored\n");
            std::fs::write(
                log,
                cases + "test result: ok. 1 passed; 0 failed; 2 ignored;",
            )
            .unwrap();
        }
        namespace_tests(
            &util::repo().join("components/dnsmasq/Cargo.toml"),
            HOST,
            output.path(),
            &Env::new(),
            &mut |command: &[String], log: &Path, _: &Env| {
                if command.contains(&"--list".to_owned()) {
                    let listed = if command.contains(&"--bin".to_owned()) {
                        format!("{name}: test\n{}: test\n", DNS_EXTERNAL[0])
                    } else {
                        String::new()
                    };
                    std::fs::write(log, listed).unwrap();
                } else {
                    std::fs::write(log, format!("test {name} ... ok\n")).unwrap();
                    executed.push(command.to_vec());
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(executed.len(), 1);
        assert!(executed[0].contains(&name.to_owned()));
        assert!(executed[0].contains(&"--exact".to_owned()));
    }

    #[test]
    fn ujail_release_case_is_required_and_narrowly_classified() {
        let dir = TempDir::new("ujail-classification");
        let log = dir.path().join("test.log");
        let valid = "test elf::tests::release_dependencies ... ignored, needs release\n\
                     test result: ok. 1 passed; 0 failed; 1 ignored;";
        std::fs::write(&log, valid).unwrap();
        for step in ["test-default", "test-all-features"] {
            verify_suite("components-ujail", step, &log).unwrap();
        }
        assert!(verify_suite("components-ujail", "example-other", &log).is_err());
        assert!(verify_suite("components-ubus", "test-default", &log).is_err());
        for bad in [
            valid.replace("release_dependencies", "other"),
            format!(
                "test lost ... ignored\n{}",
                valid.replace("1 ignored", "2 ignored")
            ),
            "test result: ok. 1 passed; 0 failed; 0 ignored;".into(),
        ] {
            std::fs::write(&log, bad).unwrap();
            assert!(verify_suite("components-ujail", "test-default", &log).is_err());
        }
    }

    #[test]
    fn odhcp6c_external_case_is_required_and_narrowly_classified() {
        let dir = TempDir::new("odhcp6c-classification");
        let log = dir.path().join("test.log");
        let valid = "test client::oracle::offline_reference ... ignored, needs C source\n\
                     test result: ok. 1 passed; 0 failed; 1 ignored;";
        std::fs::write(&log, valid).unwrap();
        for step in ["test-default", "test-all-features"] {
            verify_suite("components-odhcp6c", step, &log).unwrap();
        }
        assert!(verify_suite("components-netifd", "test-default", &log).is_err());
        assert!(verify_suite("components-odhcp6c", "example-other", &log).is_err());
        for bad in [
            valid.replace("offline_reference", "offline_reference_other"),
            format!(
                "test lost ... ignored\n{}",
                valid.replace("1 ignored", "2 ignored")
            ),
            "test result: ok. 1 passed; 0 failed; 0 ignored;".into(),
        ] {
            std::fs::write(&log, bad).unwrap();
            assert!(verify_suite("components-odhcp6c", "test-default", &log).is_err());
        }
    }

    #[test]
    fn empty_filtered_or_wrong_private_results_are_not_success() {
        let dir = TempDir::new("libtest");
        let log = dir.path().join("test.log");
        for bad in [
            "",
            "test result: ok. 0 passed; 0 failed; 0 ignored;",
            "test result: ok. 1 passed; 0 failed; 1 ignored;",
        ] {
            std::fs::write(&log, bad).unwrap();
            assert!(test_evidence(&log).is_err());
            assert!(verify_private(&log, &BTreeSet::from(["wanted".into()])).is_err());
        }
        std::fs::write(&log, "test different ... ok\n").unwrap();
        assert!(verify_private(&log, &BTreeSet::from(["wanted".into()])).is_err());
    }

    #[test]
    fn process_harness_and_ignored_tests_cannot_disappear_behind_green_libtest() {
        let dir = TempDir::new("process");
        let log = dir.path().join("test.log");
        std::fs::write(&log, "test result: ok. 10 passed; 0 failed; 0 ignored;").unwrap();
        for name in ["components-procd", "components-dnsmasq"] {
            assert!(verify_suite(name, "test-all-features", &log).is_err());
        }
        std::fs::write(
            &log,
            "test lost ... ignored\ntest result: ok. 10 passed; 0 failed; 1 ignored;",
        )
        .unwrap();
        assert!(verify_suite("components-netifd", "test-default", &log).is_err());
    }

    #[test]
    fn offline_wan_pair_is_classified_by_exact_crate_and_test() {
        let dir = TempDir::new("wan-classification");
        let log = dir.path().join("test.log");
        let rows = "test native_image::tests::substitution_on_a_stock_rootfs ... ignored\n\
                    test native_image::wan::tests::pinned_release_pair ... ignored, needs release\n\
                    test result: ok. 1 passed; 0 failed; 2 ignored;";
        std::fs::write(&log, rows).unwrap();
        verify_suite("tools-owrt-tools", "test-default", &log).unwrap();
        let wan = "test native_image::wan::tests::pinned_release_pair ... ignored, needs release\n\
                   test result: ok. 1 passed; 0 failed; 1 ignored;";
        std::fs::write(&log, wan).unwrap();
        assert!(verify_suite("components-netifd", "test-default", &log).is_err());
        let typo = wan.replace("release_pair", "release_pair_other");
        std::fs::write(&log, typo).unwrap();
        assert!(verify_suite("tools-owrt-tools", "test-default", &log).is_err());
    }

    #[test]
    fn compilation_failure_cannot_be_reported_as_success() {
        let folder = TempDir::new("failure");
        let error = execute(
            &strings(["sh", "-c", "exit 7"]),
            &folder.path().join("failure.log"),
            &util::current_env(),
        );
        assert!(error.unwrap_err().to_string().contains("exited 7"));
    }
}
