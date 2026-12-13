# Offline engineering checks

Run these scripts from the root of a trusted full checkout on disposable x86-64
Linux. Fetch the PR history and tags, not just the merge commit. Snapshots use
`git archive`, so uncommitted changes are not candidates. No image, target
device or running service is needed. Keep the scratch directory outside the
checkout; use a different path for every run. No test output belongs in Git.

## Prepare inputs

Use Bash, Python 3.10+, GNU tar, Git, curl, taskset, a C compiler, pkg-config,
json-c **0.18** development files and `libjson-c.so.5`. Use the toolchain in
`rust-toolchain.toml` and the repository's Cargo fork. Install in a fresh CI
account: the installer writes `~/.local/bin/cargo`. With dependencies and
upstream archives already cached, skip the downloads. The scripts themselves
build offline, check versions and verify source archive hashes before use.

```bash
set -euo pipefail
T=$(mktemp -d)
mkdir "$T/ref"
git rev-parse 'v0.4.1^{commit}' '9ff2a206^{commit}' '417b83b2^{commit}' '5a4a8d36^{commit}'
sh tools/install_cargo.sh
export PATH="$HOME/.local/bin:$PATH"
cargo -V | grep -F 'huacnlee/cargo 0.103.0-1'
rustc -V | grep -F 'rustc 1.100.1 '
for m in components/*/Cargo.toml tools/benchmark/Cargo.toml tools/owrt-tools/Cargo.toml; do
  cargo fetch --locked --manifest-path "$m"
done
for input in libubox:7dd12784 ubus:24864e78 ubox:6f78fa49 uci:66127cd7 \
  uhttpd:373145f72c884c36a2b16f7f47e74ffae06bd754; do
  name=${input%:*}
  curl -fsSL "https://codeload.github.com/openwrt/$name/tar.gz/${input#*:}" -o "$T/ref/$name.tar.gz"
done
```

## Native Linux

Use default Cargo target directories, no target override or custom compiler
flags. The HTTP profile runs **only** its in-memory `head_` stages. Local
broker stages use anonymous Unix socket pairs, not listeners.

```bash
python3 -B tools/audit/measure.py "$T/bench"
python3 -B tools/audit/mutate.py "$T/mutations"
python3 -B tools/test_r1_reference_oracle.py
python3 -BOO tools/test_r1_reference_oracle.py
cargo test --offline --locked --manifest-path tools/owrt-tools/Cargo.toml \
  --bin owrt-tools -- history::tests::
cargo test --offline --locked --manifest-path components/ubus/Cargo.toml --lib -- json::tests::
cargo test --offline --locked --manifest-path components/httpd/Cargo.toml \
  --bin httpd-rs -- http::head_cache_tests:: peeked_heads_reset masking_preserves
cargo test --offline --locked --manifest-path components/ubus/Cargo.toml --lib -- \
  large_body_keeps_header_deadline server_io_budget request_deadline reply_data_keeps
cargo test --offline --locked --manifest-path components/dnsmasq/Cargo.toml --lib -- \
  dns::cache::tests:: dns::cache::name_index::tests:: dns::cache::prefetch_math_tests:: \
  dns::wire::tests:: dns::process::tests:: dns::cache_engine::tests:: \
  dns::cache_engine::plain_udp_tests::
cargo test --offline --locked --manifest-path components/dnsmasq/Cargo.toml --lib -- \
  dns::reply::tests:: dns::forward::tests:: completion_sink_precedes_filter \
  bogus_cache_event_keeps_matching_owner clipped_tcp_rr_runs_bogus \
  dns::tcp_service::tests::non_query_opcode_reply_skips \
  failed_sink_preserves_servfail dns::edns_policy::tests:: dns::service::tests::
cargo test --offline --locked --manifest-path components/dnsmasq/Cargo.toml --lib -- \
  dhcp::lease::tests:: dhcp::lease_file::tests:: dhcp::persistence::tests:: \
  dhcp::files_runtime::tests:: config::dhcp::host::tests:: \
  config::dhcp::host_files::tests:: config::ethers::tests::
compare() {
  for check in wire uci http ubusd_acl; do
    python3 -B "tools/audit/check_$check.py" "$T/ref" "$T/$1-$check"
  done
}
compare native
```

* `measure.py`: defaults to the first permitted CPU; use `--cpu N` to pin
  another one. Nine alternating pairs, same examples on archived v0.4.1 and
  HEAD with call-site adaptations only. `summary.csv` contains median ns/op,
  median absolute deviations and paired wins. Host, history, cache, DHCP and UDP DNS
  use process CPU time; HTTP and broker use elapsed time. Heap CSVs and raw stage
  files report allocator requests, **not** RSS. Do not interpret these as
  end-to-end, device or C vs Rust speed measurements.
  The log fixtures include 2 MiB history populated with 653 messages (267
  kernel) as counted in [v0.3.2](../../docs/releases/v0.3.2.md), plus a separate
  32,768-insert eviction workload. Contents are synthetic, not captured logs.
* For `--groups dns`, mount the same probe in each **disposable** daemon
  module. Time construction of the synthetic completed event (including the
  input clone), policy, extraction, recipient projection and response drop
  on a warm daemon. Forward-table setup occurs before timing. The separate
  heap checks record retained and peak bytes, calls, reallocations and total
  packet capacity for a single warmed completion. No DNS sockets or files.
* `--groups dhcp`: no daemon, inotify, real leases, network, fsync or
  scripts. In `bank-B-H-O`, time staged parsing of H host and O option
  rows with B retained main rows. Page cache warm; no files for zero
  counts. `publish-B-H-O` also constructs the Ethers owner, selects its
  base, replaces its file bank and takes the resulting host snapshot,
  matching these particular owner operations, **not** a policy rebuild.
  Benchmark accessors exist only inside the disposable archives.
  `leases-N-BOOL` writes N leases to a fresh byte vector with optional
  agent/vendor rows. Six and 150 lease scales follow the
  [historical protocol](https://github.com/WenliangCao/owrt-rs/blob/8c5e4295171afb1c4d331a1c338ee1da89ddf8d2/docs/dnsmasq/audits/device-perf-20261014/protocol-v3-home-dhcp.md);
  synthetic **file** sizes are not claims about deployed populations.
  Compare CPU and heap separately. The index on bigger inputs trades
  temporary storage for fewer scans; an unchanged publish peak can
  conceal a higher peak during parsing.
* The host-only `--groups history` check first resolves every historical
  mapping outside the timed interval. It then times a middle-row lookup,
  including reading and validating the complete file on each call. Its
  heap CSV reports name, retained bytes, peak bytes, allocs, reallocs.
* `mutate.py`: individual edits against passing controls on 9ff2a206 and HEAD.
  Separately, 24 JSON, commit-map, RR-filter, wire-name, address and TCP
  mutations keep production code fixed at HEAD and vary only the six
  corresponding test modules (5a4a8d36 vs HEAD). `--prior-tests`
  accepts an equivalent earlier commit when reproducing from a local mirror.
  The 13 DHCP edits instead freeze v0.4.1 production and compare its tests
  with the current host parser, reload, staged bank and lease test modules.
  A build error, missing control or timeout invalidates the run. This is a
  targeted sensitivity check, not a repository-wide mutation score.
* `check_wire.py`: digest, blob, JSON, history and log policy. The Rust
  before/after byte comparison is separate from the C comparison. Pin the
  eleven C ring sentinels and the pre-fix duplicate-field witness explicitly.
* `check_uci.py`: CLI and reload baseline bytes. Only the temporary Rust
  dispatch adapter is replaced by a capture sink, not a real ubus delivery.
* `check_http.py`: positive request headers with C dispatch replaced by a
  counter. `check_ubusd_acl.py`: synthetic identities and ACL projections.
  Neither tests a daemon startup or an actual account.

## AArch64 cross-check

In the same shell, with the matching Rust target, zstd and qemu-aarch64
available (tested with QEMU 10.0.13), run the following in a subshell.
The json-c reference and the C ACL projection stay on the host. Do not
compare QEMU timings with native performance.

```bash
(
  file=openwrt-sdk-25.12.6-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64.tar.zst
  curl -fsSL "https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/$file" -o "$T/sdk.zst"
  echo "1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e  $T/sdk.zst" | sha256sum -c -
  tar --zstd -xf "$T/sdk.zst" -C "$T" --wildcards '*/staging_dir/toolchain-aarch64*' '*/staging_dir/target-aarch64*' '*/staging_dir/host/lib/*'
  export STAGING_DIR="$(realpath "$T"/openwrt-sdk-*/staging_dir)"
  export TOOLCHAIN="$(realpath "$STAGING_DIR"/toolchain-*)"
  export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
  export CC_aarch64_unknown_linux_musl="$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc"
  export AR_aarch64_unknown_linux_musl="$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-ar"
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$CC_aarch64_unknown_linux_musl"
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER="$(command -v qemu-aarch64)"
  export QEMU_LD_PREFIX="$TOOLCHAIN"
  compare sdk
  python3 -B tools/audit/size_sdk.py "$T/size"
)
```

`sizes.csv` compares default-feature service ELFs at 9ff2a206 and HEAD with
the same linker flags. These are not PGO, packaged or compressed image sizes.

## DNS filters, TCP policy, UDP completion, DHCP files and cache transfer

With the same `T` as above, plus CMake, make, patch, binutils and xz, prepare
a **native** reference. The SDK comparison recompiles its source list rather
than using any host object. Run the comparisons independently: a mismatch exits
nonzero. The two profiles can disagree, so report both. In particular, the C
assignment of a negative remaining lifetime to `unsigned long` is not portable;
a host result cannot define the target contract.

```bash
D=$T/cache
mkdir "$D"
curl -fsSL https://sources.openwrt.org/dnsmasq-2.93.tar.xz -o "$D/src.tar.xz"
patches=https://raw.githubusercontent.com/openwrt/openwrt/64900e756efa667774214f9c6b17c113222e01f7/package/network/services/dnsmasq/patches
curl -fsSL "$patches/100-remove-old-runtime-kernel-support.patch" -o "$D/100.patch"
curl -fsSL "$patches/200-ubus_dns.patch" -o "$D/200.patch"
(
  cd "$D"
  sha256sum -c - <<'HASHES'
0c00d4e5c97c8306e5fb932b348b34269c9c29a0e7df0e8e82958b407092bc19  src.tar.xz
abaf5832b92619d141d58a5a81ae785ba48f3f38f3bd41e2fdd4f42b66826a45  100.patch
c1aaa1b2bec2d2519f40f3754a2c53be6fc1c213a17cd6a566116a3f109d7ed2  200.patch
f4d6b5511e66b56027ba818d2a0e1dfe544077909d54921ad7a27b37abbb3719  ../ref/libubox.tar.gz
2593c373bc43d7c7417d3585935913df0b375430a4365cec9f60a929e006b3af  ../ref/ubus.tar.gz
HASHES
  tar -xf src.tar.xz
  for p in 100.patch 200.patch; do patch --fuzz=0 -d dnsmasq-2.93 -p1 < "$p"; done
  for n in libubox ubus; do mkdir "$n"; tar --strip-components=1 -xf "../ref/$n.tar.gz" -C "$n"; done
)
sh tools/dnsmasq/build_reference.sh "$D/dnsmasq-2.93" "$D/libubox" "$D/ubus" "$D/ref"
python3 -B tools/dnsmasq/test_c_cache_diff.py
export CARGO_NET_OFFLINE=true
# Native shell:
python3 -B tools/audit/check_dns.py "$D/ref" "$D/native-filter"
python3 -B tools/dnsmasq/c_cache_diff.py --reference "$D/ref" --out "$D/native"
# Separately, inside the SDK subshell:
python3 -B tools/audit/check_dns.py "$D/ref" "$D/sdk-filter"
python3 -B tools/dnsmasq/c_cache_diff.py --reference "$D/ref" --out "$D/sdk" --sdk
```

The SDK invocation expects the extracted ubus and libubox sources alongside
the native reference. If they are in another directory, pass
`--support-sources DIR` containing both trees to `check_dns.py`.

`check_dns.py` compares both v0.4.1 and HEAD to the **C** filter for 384
inputs (no match, conservative no-op and actual elision). The same command
also compares 864 TCP policy answers to C, byte for byte. It supplies the
missing include for `tcp_caller_driver.c` in the temporary directory by
extracting the pinned `domain_no_rebind` and `process_reply` definitions.
The driver sends diagnostics only to stderr. The Rust adapter invokes
`finish_reply_with_edns` at the same fixed time with no cache sink. Nine
configurations cover aliases, response filters, AD, CD, A/AAAA, CNAME,
address and suffix decisions with and without OPT. The TCP comparison
does **not** cover stream handling, cache publication or ubus callbacks.

Separately, compare 528 UDP completions to **released Rust**, not C: 22 modes ×
1/2/8 recipients × 1/4/32/64 addresses × cache off/on. Negative and error
controls lack answers by design. Check wire bytes, recipient context, retained
capacities, logging and selected cache/RCODE counters, including CNAME,
allowed suffixes, rejected addresses and blocked/negative EDE. The final-record
type/class marker exercises the signed-envelope branch, not cryptography.
This does not test transport, an actual DNS client or a running server.

The same script checks **60 C DHCP file cases** per Rust revision:
15 sizes × main vs file-only first address × lease extensions off/on.
Compare two consecutive `reread_dhcp` passes per case to staged Rust,
and check the synchronous Rust projection too. Selected host names,
addresses, option values, order and raw `lease_update_file` output must
match exactly. Check the two expected duplicate line numbers and read
order in each language's diagnostic format, not stderr byte equality.
Lease initialization uses no database or script. The C writer then uses
an anonymous temporary file, not a configured daemon path. No device,
directory notification, transport or durable I/O claim follows.

To isolate a cache baseline, archive `components`, `tools/dnsmasq` and
`rust-toolchain.toml` at 9ff2a206 and copy the current `tools/dnsmasq/c_cache_diff.py`
and `components/dnsmasq/src/dns/cache_reverse_transfer_tests.rs` over the
archived test adapters. Do not overwrite production sources. In both trees,
set `RUSTFLAGS="--remap-path-prefix=$PWD=/src"` before the DNS comparison.
Reuse the verified reference, choose fresh output paths and compare the printed
C driver hashes before attributing a difference to the Rust revision. Do not
run a listener or use a system configuration.

The three-name PTR diagnostic verifies each side's actual bucket and LRU order.
The C mixer reads pointer-bearing table bytes; its bucket order need not match
a different executable. The diagnostic does **not** turn a cross-process
mismatch into a pass. Any accepted alternate must still be an entire observed
C run, never sorted output fields or a splice of observations.
