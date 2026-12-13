# Reproduce the wireless evidence

Use an unprivileged x86-64 Linux CI host with **no live OpenWrt paths, network or
wireless devices**. No service is started and no image is booted. The fixtures
substitute service, command, file and device effects, not a sandbox for unknown
code. Use only the pinned public inputs; use a short executable scratch directory
without spaces. Do not copy wireless configurations or credentials from a router.

## Inputs

* Full checkout including `6254af6a83417186080ee5703ff1077645548ad6`, the common
  pre-rewrite source (after #31). Use the repository toolchain,
  `huacnlee/cargo 0.103.0-1`, rustc 1.100.1, rustfmt, Clippy and
  `aarch64-unknown-linux-musl` std. Warm, locked Cargo cache. No target dir
  override, release profile overrides, custom Rust flags or cache cleanup.
* Here: Debian Linux x86-64, CPython 3.12, GCC 14.2, GNU binutils (readelf/size), GNU tar with zstd,
  squashfs-tools, json-c headers and `libjson-c.so.5`, `libmd.so.0`,
  QEMU user-mode 10.0.13 on PATH. The host render trial links the runtime
  libraries, not a substitute hash implementation. Host library SHA-256:
  `e89c0b57f2cb3b2b6aea9231fe8cec777ba4a553a790fc2cb68673c34fde5149`
  (json-c) and `1c8c51474c0eb67dabd9f1605097eb58195cdabef64427ae17cfcd2053c37479`
  (libmd). Different shared pages and CPU scheduling affect even diagnostic
  RSS, PSS and timings.
* `SDK` below is the extracted [OpenWrt 25.12.6 Filogic SDK](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/),
  archive SHA-256 `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`.
  Include `staging_dir/host` with hidden binaries and wrapper libraries, not
  only the GCC 14.3 toolchain. The runner verifies SDK host apk and mksquashfs4.
* `INPUTS/v041.bin` is the [v0.4.1 release](https://github.com/WenliangCao/owrt-rs/releases/tag/v0.4.1)
  asset `openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin`,
  **not** the same-named official image. `INPUTS/upstream` holds
  [ucode source](https://sources.openwrt.org/ucode-2026.01.16~85922056.tar.zst).
  See also [the #23 inventory](../rewrite-discovery/data/) and
  [the script and schema pins](../../../tools/wireless/profile.sha256).

Prepare the immutable fixtures once (absolute `INPUTS` and `SDK`):

```sh
set -eu
scratch=$(mktemp -d)
V=$scratch/v041
archive="$INPUTS/upstream/ucode-2026.01.16~85922056.tar.zst"
echo "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38  $INPUTS/v041.bin" | sha256sum -c -
echo "8c6f586f90e704827dc8736bf3726d15989a978c6a726a52d51e33f8019403b6  $archive" | sha256sum -c -
tar -xOf "$INPUTS/v041.bin" sysupgrade-xiaomi_mi-router-ax3000t/root > "$scratch/v041.sq"
unsquashfs -processors 1 -no-xattrs -no-progress -excludes -d "$V" "$scratch/v041.sq" dev/console
export STAGING_DIR="$SDK/staging_dir"
tc=$(realpath "$STAGING_DIR"/toolchain-*)
host="$STAGING_DIR/host/bin"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$tc/bin/aarch64-openwrt-linux-musl-gcc"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER="$(command -v qemu-aarch64)"
export CC_aarch64_unknown_linux_musl="$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"
export AR_aarch64_unknown_linux_musl="$tc/bin/aarch64-openwrt-linux-musl-ar"
export QEMU_LD_PREFIX="$tc"
export CARGO_NET_OFFLINE=true
unset CARGO_BUILD_TARGET
tools/cargo.sh -V
```

## One-command reproduction

From the repository root, with the above inputs and **new** output directory:

```sh
python3 -B tools/wireless/reproduce.py "$V" --archive "$archive" --out "$scratch/results" --apk "$host/apk" --mksq "$host/mksquashfs4"
```

Optional `--include /path/to/include` if json-c headers live outside
`/usr/include/json-c`. Use Python without `-O`. Leave the fixed build slot
`/tmp/owrt-wireless-final` unused before starting. The runner creates and
removes its own private slot, **not** Cargo's shared cache. To avoid a collision
choose another fresh `--work` path; paths can affect binary digests even when
source remapping is enabled. Keep the output outside that slot.

1. `dependencies.py` compares 165 installed APKs and the #23 inventory,
   runs eight offline removal **simulations** against a disposable APK
   database, and records lexical consumers. No package is uninstalled.
2. `build.py` stages the pinned baseline and one candidate snapshot, then
   builds baseline, plain, wireless and wireless+WAN netifd ELFs in the same
   SDK slot. It checks feature markers and static ELF headers, records section
   sizes, copies out those binaries and creates
   four same-compressor size proxies. These are **not valid firmware**.
3. `check.py` regenerates the hash-pinned input set from local release files,
   including the real ucode script and BusyBox ash dispatcher. `--projected`
   adds `uci.py` and a temporary example against the original netifd UCI
   reader. The verifier checks exact named test receipts, not only exit codes.
   It replays on host and target under QEMU, mutates one value per negative
   control, verifies APK ownership, integration and recovery order, and runs
   both standalone interpreter entries for help/invalid dispatch under QEMU.
   `trace.py` runs the release fixtures again with named functions instrumented.
   It must reproduce the original JSON files byte for byte.
   `sweep.py` adds the separate paired property and HE screen, testing
   both literal and normalized driver names. It rejects any unexpected
   upstream exception rather than shrinking the sample.
   `receipts.py` catalogs both sets of setup inputs, the 64 extra policy
   overrides and the schema validation probes. `native_trace.py` adds
   first-entry markers to a disposable Rust source copy only. Neither
   instrumented tree participates in timing or image assembly.
4. `bench.py` builds temporary release examples for the same source pair.
   `handler.py` independently compiles the corresponding host ucode at `-Os`,
   checks 128 pinned traces and 64 overrides, then measures both implementations
   singly and in batches of eight **fresh processes**. Check
   `results/data/*.csv`, not the output artifacts, into evidence only after
   checking the [frozen plan](PLAN.md) and [coverage boundaries](COVERAGE.md).
   Never discard trials that fail the noise gate. Results vary by host.
   New results are `handler.csv` and `handler-he.csv`; the historical
   first replication (`handler-replication.csv`) and first corrected run
   (`handler-corrected.csv`) stay in Git. The runner does not relabel a
   fresh trial as historical.
   Use `python3 -B tools/wireless/summary.py docs/reviews/native-wireless/data`
   to inspect all recorded trials independently of reproduction.

The experiments here ran stage by stage. To check **only** the committed raw
trial order, medians, thresholds, call counts and size deltas without an SDK:

```sh
python3 -B tools/wireless/summary.py docs/reviews/native-wireless/data
```

The historical alternate `dynamic-prototype.csv` is not a build of the final
code. To repeat that screen without overwriting any results, use a separate
worktree of `ba39d48fc8698d8cb1abb26cfcd61be81d85b94a` and the same inputs:

```sh
git worktree add --detach "$scratch/prototype" ba39d48fc8698d8cb1abb26cfcd61be81d85b94a
(cd "$scratch/prototype" && python3 -B tools/wireless/bench.py "$V" "$scratch/results/cases" --out "$scratch/prototype-trial")
```

Do not interpret the old screen's helper counts as the final direct-link
implementation. It predates the native wdev adapter.

## Focused checks

```sh
python3 -B tools/wireless/check.py "$V" --sdk --projected --out "$scratch/cases"
python3 -B tools/wireless/sweep.py "$V" "$scratch/cases" --sdk --out "$scratch/sweep.csv"
tools/cargo.sh test --offline --locked --all-features --manifest-path components/netifd/Cargo.toml --bin netifd-rs wifi::
tools/cargo.sh test --offline --locked --all-features --manifest-path components/netifd/Cargo.toml --bin netifd-rs wireless::
tools/cargo.sh test --offline --locked --manifest-path components/platform/Cargo.toml genl::
tools/cargo.sh test --offline --locked --manifest-path components/rpcd/Cargo.toml iwinfo::
tools/cargo.sh test --offline --locked --manifest-path tools/owrt-tools/Cargo.toml
for crate in components/platform components/rpcd components/netifd tools/owrt-tools; do
    tools/cargo.sh fmt --manifest-path "$crate/Cargo.toml" -- --check
    tools/cargo.sh clippy --offline --locked --all-targets --all-features --manifest-path "$crate/Cargo.toml" -- -Dwarnings
done
```

Use a normal host CI worker for the unrelated tests that bind named Unix
listeners; the restricted lab denied `UnixListener::bind` in the existing
radio-retry fixture. No test was weakened. The ignored release oracle and
archive trial need their own inputs, supplied by the reproduction runner.
