# Reproducing the WAN lease measurements

Run from the root of this PR, as an unprivileged user in an isolated offline
Linux x86-64 CI workspace. No attached router, network namespace, privileged
commands, running daemon, live OpenWrt paths, private files or credentials.
Use trusted inputs and a short executable scratch path without whitespace.
The synthetic harness relocates absolute paths and replaces or redirects
service calls; it is **not** a security sandbox. Linux shebang exec, unnamed
AF_UNIX socket pairs, fork, memfd and temporary regular files are required.

## Inputs

* Full checkout with Git objects (including `98ac07f5`, the #28 head
  `c7add325` and merged baseline `f8b886f8`). Native-image tests also
  check archived source, including `5fc38225`. Use a full clone rather
  than a single-commit archive. Warm, locked Cargo cache, no target
  directory override, release profile overrides or custom RUSTFLAGS.
* Debian 13, glibc, GCC 14.2.0, libjson-c.so.5 and headers, dynamically
  linked BusyBox 1.37.0 (Debian 1:1.37.0-6+b9), CPython 3.12.16,
  QEMU user-mode 10.0.13, rustc 1.100.1, rustfmt, Clippy, musl target
  `aarch64-unknown-linux-musl`, huacnlee/cargo 0.103.0-1. Have
  `cargo`, `qemu-aarch64` and `busybox` on PATH. Use a dedicated short
  TMPDIR with several GiB available. Exact host timings, allocation counts,
  libc behaviour and binary hashes can change with the environment.
* `$SDK` and `$IB` are the extracted SDK (GCC 14.3.0) and ImageBuilder
  roots from the [OpenWrt 25.12.6 Filogic directory](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/),
  archive SHA-256 respectively
  `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e` and
  `8ce0da1e2fb3d0454ebeb1e3df5705f2145e09ffe6f00d5077c18369719daf83`.
  Keep ImageBuilder's hidden binaries and wrapper libraries. The harness
  checks the actual APK and mksquashfs binaries before use.
* `$INPUTS/v041.bin` is the [v0.4.1 release](https://github.com/WenliangCao/owrt-rs/releases/tag/v0.4.1)
  asset `openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin`,
  not the same-named official image. `$INPUTS/upstream` contains
  [pinned libubox](../rewrite-discovery/data/upstream.csv) from
  [OpenWrt sources](https://sources.openwrt.org/libubox-2026.06.19~7dd12784.tar.zst).
  As in [#28](../roadmap-execution/README.md), prepare local fixtures
  once; this never starts the firmware:

```sh
set -eu
scratch=$(mktemp -d)
V=$scratch/v041
U=$scratch/libubox
mkdir "$U"
archive="$INPUTS/upstream/libubox-2026.06.19~7dd12784.tar.zst"
echo "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38  $INPUTS/v041.bin" | sha256sum -c -
echo "82f1a83069c0636722fc1c57d567a21f8b14d14904c8bf10059d2a467edd2a10  $archive" | sha256sum -c -
tar -xf "$archive" -C "$U" --strip-components=1
tar -xOf "$INPUTS/v041.bin" sysupgrade-xiaomi_mi-router-ax3000t/root > "$scratch/v041.sq"
unsquashfs -processors 1 -no-xattrs -no-progress -excludes -d "$V" "$scratch/v041.sq" dev/console
```

## One-command benchmark and validation

Use a **new output directory**. Add `--json-include /path/to/json-c` if the
headers are not in /usr/include/json-c.

```sh
python3 -IB tools/wan-events/run.py --release "$V" --libubox "$U" --staging "$SDK/staging_dir" --imagebuilder "$IB" --output "$scratch/results"
```

The command builds the application, not the #28 planner, using the
release linker settings for size. It also builds the off-device observer,
C oracle, measurement helpers and disposable test projections. It runs both
sets of targeted tests and Clippy, installed-package owner checks and
disposable trial archive validation with a synthetic empty backup,
synthetic BusyBox PID selection, the script comparison, fault injection,
request/handler projections,
mutation controls, guest process traces, allocation controls, CPU samples
and four SquashFS constructions. Deterministic receipts must match the
committed comparison, fault, projection and mutation records. It does not
run a client against a DHCP server. Time and size receipts are observations
of the current run, not reproducible-hash release qualification.

For protocol authors, just the two fixed producer snapshots:

```sh
python3 -IB tools/wan-events/run.py --producers-only --release "$V" --libubox "$U" --staging "$SDK/staging_dir" --output "$scratch/producers"
```

To check the committed 47 legacy fingerprints, projection totals, raw
sample order and recomputed summary **without** an SDK or new measurements:

```sh
python3 -IB tools/wan-events/test_receipts.py
```

The regular repository gate also discovers these receipt checks. The
full experiment is deliberately not automatic CI: it needs pinned foreign
ELFs and offline build inputs. [Coverage and precise scope](COVERAGE.md).
