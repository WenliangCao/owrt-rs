# Offline engineering checks

Run these scripts from the root of a trusted full checkout on disposable x86-64
Linux. Fetch the PR history and tags, not just the merge commit. Snapshots use
`git archive`, so uncommitted changes are not candidates. No image, target
device or running service is needed. Keep the scratch directory outside the
checkout; use a different path for every run. No test output belongs in Git.

## Static ledger

`python3 -B tools/audit/check_review.py --checkout` checks the
[review descriptor](../../docs/reviews/engineering-review.json) and
[Rust ledger](../../docs/reviews/engineering-rust.csv) against both pinned Git trees.
Omit `--checkout` to check the historical snapshots after later development.
`original` means the file was read by source intervals at the initial
snapshot and is unchanged; `patched` adds review of every zero-context
diff hunk; `new` covers a complete added file. The script can verify
identities, ranges of change and declared rules, **not** the quality of a
reading, behavior, mutation sensitivity, target verification or deployment.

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
python3 -BOO tools/audit/check_receipts.py
python3 -B tools/test_r1_reference_oracle.py
python3 -BOO tools/test_r1_reference_oracle.py
cargo test --offline --locked --manifest-path tools/owrt-tools/Cargo.toml \
  --bin owrt-tools -- history::tests:: util::tests:: bench::stats::tests:: \
  invalid_counts_errors_and_latency_are_rejected replaced_process_is_rejected \
  derived_percentiles_and_rate_must_match_raw_samples invalid_raw_samples_and_nonfinite_wall_are_rejected \
  even_sample_median_uses_native_half_up_index timing_fields_do_not_export_unrelated_payloads \
  run_summary_retains_dispersion shared_cpu_is_counted_once_and_warmup_has_a_denominator \
  replaced_server_invalidates_the_group missing_operations_in_one_client_invalidate_the_group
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
service_projections() {
  python3 -B tools/audit/check_records.py "$T/$1-records"
  cargo test --offline --locked --manifest-path components/netifd/Cargo.toml --bin netifd-rs -- \
    interface::tests:: device::tests::macaddr_is_lowercase_hex
  cargo test --offline --locked --manifest-path components/procd/Cargo.toml --lib -- \
    an_invalid_instance_always_counts_as_changed data_alone_does_not_count_as_a_config_change \
    jail_fields_alone_require_restart
  cargo test --offline --locked --manifest-path components/httpd/Cargo.toml --bin httpd-rs -- \
    http::head_cache_tests:: peeked_heads_reset masking_preserves response_header_boundary \
    parses_request_and_rejects_conflicting_framing html_escape_matches_uh_htmlescape
  cargo test --offline --locked --manifest-path components/fw4/Cargo.toml --lib -- \
    disabled_forward_rule_is_byte_for_byte_stock offload_device_set_is_sorted
  cargo test --offline --locked --manifest-path components/rpcd/Cargo.toml --bin rpcd-rs -- \
    iwinfo::tables::tests:: iwinfoobj::tests::country reply::tests::
  cargo test --offline --locked --manifest-path components/odhcpd/Cargo.toml --lib -- \
    leases::tests:: declined_iid_keeps_current_ubus_addresses_without_a_bound_lease
  cargo test --offline --locked --manifest-path components/dnsmasq/Cargo.toml --bin dnsmasq-rs -- \
    no_hosts_keeps_explicit_addn_hosts addn_hosts_directory_uses_sorted_files_and_ignores_backups \
    ordinary_hosts_diagnostics_include_the_source
}
compare() {
  service_projections "$1"
  for check in wire uci http ubusd_acl; do
    python3 -B "tools/audit/check_$check.py" "$T/ref" "$T/$1-$check"
  done
}
compare native
```

* `measure.py`: defaults to the first permitted CPU; use `--cpu N` to pin
  another one. Nine alternating pairs, same examples on archived v0.4.1 and
  HEAD with call-site adaptations only. `summary.csv` contains median ns/op,
  median absolute deviations and paired wins. Host, history, records, routes, cache, DHCP and UDP DNS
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
  Further cases exercise lowercase hex, integer and mixed means, and the
  original native sample-to-number conversion versus borrowed samples.
  Report bytes must match Python's four JSON layouts on 256 nested records,
  including non-BMP and control characters. The live-byte delta after
  `TempDir::keep`, explicit removal and dropping the returned path depends
  on the CI account's temp path; compare within the same environment.
* `--groups routes` and `check_records.py`: a second, isolated example in
  netifd. Compare 96×96 route pairs against the old ordering and a tuple of
  integer keys and raw address bytes. This is **vlist** equality, not kernel
  route identity. Keep the input clone and stable sort in the measured
  tie-heavy 4/32/128 cases. Check 512 framed interface payloads (four
  scales × four states × 32 combinations), including point-to-point,
  assignment, active/inactive, IPv4/IPv6 and maximum `u8` source masks.
  Verify 256 device records varying every byte of the MAC. All inputs are
  synthetic, with fixed uptime, absent deadlines and explicit counters;
  no adapter, sysfs, shell or transport. The `neighbors-N` variant adds
  MACs to the N neighbor rows and alternates enabled and inactive; the
  ordinary `status-N` has the same N addresses, DNS rows and neighbors
  plus N IPv4 routes, N IPv6 routes, one default and a prefix section.
* `--groups records` and `check_records.py`: one disposable odhcpd example
  per revision. Use that release profile for all projections. No device
  backend, command, hook or listener. Extract exact private fw4 sorting,
  HTTP escaping, raw SSID and rpcd reply handoff expressions. For the old
  country code, inject only the active code; the old list comes from its
  own compiled table. Compare framed bytes for 253 country results, 35
  SSID prefixes and 131 escapes; check 903 sets against a sorted distinct
  reference. Offload timing includes cloning the input on both sides.
  In particular compare 128 names with 4, 8, 16, 32 and 128 distinct devices,
  not just all-unique names. The common small list bypasses the prefilter.
  For odhcpd, compare actual output bytes, ordered mapping, ubus views,
  failed publication/retry and stale files inside fresh private directories.
  Only correctness verification writes files; timing disables publication
  I/O and hooks. `renew-N-true` changes the **last** name, `false` just
  its deadline. `render-N` separately times enabled host text construction
  without opening the output path. The standalone odhcpd unit test above
  runs its own temporary marker script; never point the test at a device.
* `mutate.py`: individual edits against passing controls on 9ff2a206 and HEAD.
  Separately, 24 JSON, commit-map, RR-filter, wire-name, address and TCP
  mutations keep production code fixed at HEAD and vary only the six
  corresponding test modules (5a4a8d36 vs HEAD). `--prior-tests`
  accepts an equivalent earlier commit when reproducing from a local mirror.
  The 13 DHCP edits instead freeze v0.4.1 production and compare its tests
  with the current host parser, reload, staged bank and lease test modules.
  Fourteen rpcd reply edits freeze the 9ff2a206 implementation across
  old and current test modules. Seven host-source edits use the current
  implementation and substitute only the former and current file fixtures;
  both use a nonempty synthetic system source inside the archive, not
  the host's file. The four original reply tests include two common
  multi-frame assertions and a panic-wording check. The two retained cases
  cover the pointer witness and a shared accessor matrix including constant
  and owned bytes, single and multiple frames and the index boundary.
  Twenty netifd edits freeze 9ff2a206, including changes to field width,
  omissions, state flags, list placement and route-key ties. Replace only
  the interface test module. The original 13 tests and the nine current
  ones exercise the same production projection; the four-state typed
  sequence replaces three substring checks, and two pairs of fixtures
  become before/after assertions over the same interface.
  A build error, missing control or timeout invalidates the run. This is a
  targeted sensitivity check, not a repository-wide mutation score.
* `check_wire.py`: digest, blob, JSON, history and log policy. The Rust
  before/after byte comparison is separate from the C comparison. Pin the
  eleven C ring sentinels and the pre-fix duplicate-field witness explicitly.
  The separate R83 fixture feeds the recorded 320 mixed lengths to a
  4 KiB in-memory ring. Compare every retained ID, length and value
  against both the upstream implementation and a suffix of the inputs.
* `check_receipts.py` checks only the reviewed **last comparisons** of R60
  and R83, not the privileged setup, daemons, commands or transport. Both
  9ff2a206 and current fragments are SHA-checked before running over fresh
  temporary data. Do not update the pins without reviewing the extraction.
  Cases include an unready second radio in the uncommanded flood scenario,
  missing or malformed exit receipts and matching-but-empty histories.
  Recheck the full scenarios on the intended rootfs before target acceptance.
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
