# Native odhcp6c: acceptance evidence

This is an **opt-in protocol producer**, not a change to the default image.
Its purpose is to own DHCPv6/RA state safely and fix meaningful updates
silently lost to `ra_holdoff`, not to take credit for the scripts' CPU
cost. The strongest offline evidence is the observable C/Rust comparison
and the state models, **not** a device speedup. Storage cost increases.

[Architecture, invocation and rollback](../../../components/odhcp6c/README.md)
· [Intentional differences and RFC references](../../decisions/0037-native-odhcp6c.md)
· [Transition matrix, proof bounds, device-only gates](coverage.md)
· [Function ledger](functions.tsv) · [Verification sources](../../../tools/testsrc/odhcp6c/)

## Inputs and boundaries

Baseline `f8b886f8a34421997fbf03138969d5a194caacb0` includes all three
prerequisites. They answer different questions:

- [#23 at 3efe074e](../rewrite-discovery/README.md): the expensive script
  work (e.g. seven guest clones and four execs for one ordinary v6 update
  before the first ubus invocation) is **downstream**. Preserve the existing
  event boundary, including the inherited netifd environment. Avoid another
  parsing process or daemon. Do not copy the prototype into the client.
- [#26 at 072fe107](../ax3000t-field/RESULTS.md): in the cited H subset,
  changing the existing C setting to 60 s moved reaped-child CPU from 9.175
  to 0.915 ms/s with RA-driven work roughly every 9.5 s before suppression.
  Those windows measure neither a Rust improvement nor an isolated script.
  The device already uses this setting. The counterexample about route
  preference informs the new acceptance rule.
- [#28 at c7add325](../roadmap-execution/README.md): the consumer already
  optimizes route and resolver handling. Keep its tested input ordering,
  including source address order and the expired-prefix projection. The
  separate client is usable with the shipped callbacks; it has no build
  dependency on the parallel event-script or DHCPv4 changes.

The [v1 producer contract](https://github.com/WenliangCao/owrt-rs/blob/ae2464596fffa0a02ff563c5a98eb37a65b490e6/docs/contracts/wan-dhcp-events.md)
remains `SCRIPT DEVICE ACTION`. Client test `producer_contract` locks the
[example](https://github.com/WenliangCao/owrt-rs/blob/e439fcfce1ba43372e85d46cbb403519ec0f3a0a/components/odhcp6c/src/event.rs#L544).
The consumer team ([PR #30](https://github.com/WenliangCao/owrt-rs/pull/30))
independently replayed that **static fixture**
([harness revision](https://github.com/WenliangCao/owrt-rs/tree/3e4205809289da3eae35ad13235a8f840887d9fb/tools/wan-events),
consumer `4188fab5b41ac040b07aaf3da2f432f2ff9fddcc`). Their
[published results](https://github.com/WenliangCao/owrt-rs/blob/537fafe34b6afe9e4af3e20459bdba9b622516af/docs/reviews/wan-dhcp-events/replay.csv)
report matching
ordered 84 B withdrawal + 544 B update on stock, host and SDK/QEMU, combined
SHA-256 `2e4c5cd81e454c23b0e7c692fc4d20cb44b32a1ac143f2a35a7ed988dac685b8`.
Reproduce **in their checkout** with `python3 -IB tools/wan-events/run.py
--producers-only --release "$V" --libubox "$U" --staging "$SDK"
--output "$OUT/producers"`, where U is the unpacked libubox source.
That is not a test of a running client driving a running netifd.

There is also a test of **generated** callback records, not just the
hand-authored snapshot. A Solicit → Request → Renew fixture publishes
a binding and then withdraws both IAs. The pinned C oracle and native
producer agree on all 4,807 bytes (see Last withdrawal below).
[events.py](../../../tools/testsrc/odhcp6c/events.py) extracts the two
`SCRIPT wan6 ACTION` records (22 exported keys each) and feeds them
separately to v0.4.1 and to the host and AArch64 observers built from
[PR #30 at fe303505](https://github.com/WenliangCao/owrt-rs/tree/fe303505521cd3e75e19c18f076c99200042c306).
Inherit `INTERFACE=wan6 FAKE_ROUTES=1 DYNAMIC=1`, no tunnel plugins.
Compare exit, stdout, relocated sysctls, hook record, ordered target names
and frames, empty stderr and no native fallback. The stock script makes
one unused fw3 zone query per event, the native scripts make none.
That removal belongs to #30. The following SHA-256 values cover ordered
concatenated frame bytes, **not** stdout or JSON text:

| Callback | notify_proto bytes | SHA-256 |
| --- | --- | --- |
| bound | 84 then 620 | `006de7b212f35d5a878bdec241ca1b24afa8f716e0c11b046a7eb45392f596c6` |
| updated | 344 | `92f13dec3d8d4c9566be09f8b3d56dea6e8b5cfd635f3a3ec19b15b049092c09` |

This replays an offline lease, not an end-to-end live deployment. Each
callback has its own disposable filesystem; no continuity across netifd
instances, script failure or live bus delivery is inferred.

### Independent projections

The optional C adapters compile the pinned original functions, not a
second emulation of their inner algorithms. They replace only the required
external interactions with local fixtures, fix clocks/IDs and capture
serialization before I/O. Use **only** the generated valid examples with
these C adapters. They are test executables for a disposable environment,
not services, network tools or general input decoders.

| Check | Result and scope |
| --- | --- |
| Native test suite | 42 passed on Linux x86-64 and 42 passed with SDK/QEMU. The one externally supplied oracle test ignored by normal Cargo runs was explicitly executed by `verify.py` on both architectures. Two platform tests also passed on each. All-target Clippy with warnings denied for both crates. |
| Entry | Published C ELF and built candidate `-h`, stderr 1,691 bytes identical, empty stdout, exit 1. Pinned upstream getopt + initial writer produce [18 CLI records](../../../components/odhcp6c/fixtures/cli.tsv), SHA-256 `42ca0a8bdfaa0b7c5a85df4af547cc63e807c3037ee039be56e11f19220d5984`. Includes real netifd argument order with a synthetic device. |
| Core | 77 generated traces, 505 command rows (including resets), 6,045 output lines including 259 hook projections and 259 ubus blobs. Host C `-Os`, host C `-O3` and SDK C `-Os` vs the corresponding release-profile Rust test. Three comparator controls independently mutate route variable name, message type and prefix export; all rejected. |
| Shared output | 390,265 original text bytes, SHA-256 `e39b2bd85720c06afbb61cd58df8ce943f47425953494576c20731b6c4d924e5`. 256 identical ubus blobs. Three differ only by a deliberately corrected DMR (and containing lengths and padding): the comparator checks for the exact old encodings before replacing them. Result: 390,313 bytes, SHA-256 `a6c3db533739005fc499fbb9fcce6411736acdeb13c38b65f52727416b2c7d9c`. All remaining bytes must match including script MAP-T. |
| Renew and refresh | A separate 244 generated sequences: 196 combinations of prior and current service sets with NA-only configuration or NA+PD (both, only NA, only PD refreshed); 48 repeated RA sequences with RIO, DNS and/or SLAAC. The Renew is explicitly triggered at the same clock, not a T1 timing test. Output must agree without transformations: 1,742,482 bytes, SHA-256 `8a8d76df06a488c32fadef458d1819b54160f22c5c195654bcd430f4f5e1c7ea`. Initial bindings overlap the core cohort: do not sum these as unique paths. |
| Last withdrawal | One additional Renew trace ends with **both NA and PD withdrawn**. The first implementation incorrectly published `unbound`; pinned C publishes `updated`, empty ADDRESSES and zero-valid PREFIXES with timers and exclusion. The full separate comparison SHA-256 is `6bcb612a22c4d04db8c2ba301736bd23638aa4fc019cf0a6357448d9ba3e1cd3`. The corrected client retains these records for publication, not for a future Renew/Release. This trace is not included in the 77 or 259 above. |
| Hook overlap | The pinned parent branch attempts two forks and one cancellation for delayed `bound` followed by `ra-updated`. Rust holds a single pending snapshot, launches one real temporary hook at the deadline, preserves `bound` and ages the exported timers. This avoids one attempted launch **for this overlap**, not one per renewal. |
| Finite model | 13,122 default-route histories, 39,366 checked steps. Additional deterministic TLV generation, strict byte cuts, timers, event interleavings, transient failures, authenticated directives and process checks are itemized in the [ledger](coverage.md). No claim of full dynamic path coverage. |

### Carrier recovery

A release blocker escaped the first 41 tests. With `-i random`, the
[old link adapter](https://github.com/WenliangCao/owrt-rs/blob/16daf31878167dd9bddcc4c7d03f10e83358a64f/components/odhcp6c/src/link.rs)
cleared the IID on a carrier change but the same interface retained its
SLAAC addresses. A synthetic repeat of the same /64 therefore installed
a second address. With distinct deterministic IDs, 16 cycles filled all
17 slots; withdrawal under a new ID did not name the stale addresses.
The fix puts the first successful IID beside the interface's RA state.
Neither DHCP restarts nor link notifications own or recreate it.

`verify.py` runs the [C probe](../../../tools/testsrc/odhcp6c/carrier.c)
and the exact Rust `runtime::tests::carrier_cycles_retain_the_slaac_identity`
regression. Both start with IID 1 on `2001:db8:1234:5678::/64`, then
repeat the advertisement through 20 down/up cycles. Ten pairs are read
separately and ten coalesce. The C probe supplies RTM_NEWLINK records to
`ra_link_up` and frames to `ra_process` with the original random-mode
generator and synthetic entropy. Rust drives the scheduler with the
corresponding link-change indications, including RA readiness in the same
turn, and independently tests combined netlink parsing in `carrier_order`.
Both use **one** draw; shortening to 90 s, extending to 150 s, zero-valid
withdrawal, reappearance and natural expiry produce address counts
1 → 1 → 0 → 1 → 0. Rust also checks that a failed initial lookup retries
and a replacement owner draws a new IID. RTM_DELLINK ends the old owner;
real process supervision and kernel behavior are still D1.

Negative control: in a disposable copy only, insert `self.iid = None;`
as the first statement of `if carrier {` in `runtime.rs` and rerun the
client test command below with the filter
`runtime::tests::carrier_cycles_retain_the_slaac_identity -- --exact`.
The host and SDK/QEMU tests both reject that reset on cycle 1 (two draws,
expected one). It is a fault injection, not a live link test.

### Holdoff and control traces

Four more two-event traces have **distinct fixed oracles for both sides**.
At 10 s elapsed, 60 s holdoff, one gateway, output `remaining,metric`:

| Input | Upstream C | Native |
| --- | --- | --- |
| 1,800 s default, preference Medium → High | unchanged `1790,512` | changed `1800,384` |
| Same router changes M/O | two defaults `1790,512 1800,512` | one updated `1800,512` |
| Unchanged /0 RIO overrides the header | changed `900,640` | unchanged `890,640` |
| 30 s default, short lifetime refresh | unchanged `20,512` | changed `30,512` |

Two other substantive comparator lessons were about **measurement**.
The raw C Rebind writer alone still sees a Server ID; the dispatcher clears
both server fields first. The harness now performs that real precondition.
And state projections in the C probe are sampled at explicit stable states,
not arbitrary points during a callback. Neither measurement is a full
dispatcher-to-kernel differential.

## Costs and counterevidence

The cost hypothesis before timing: a steady RA should not allocate per
event, and overlapping delayed callbacks should save at least one fork.
Expect the statically linked binary to cost over 100 kB more. Evaluate CPU
above 5% or observed same-build noise, whichever is larger; clocks surround
a batch, not each invocation. The host was shared and not frequency-locked.
No wall-time, boot or network-throughput claim.

[Run 1](host-cpu-1.csv), [run 2](host-cpu-2.csv) and [run 3](host-cpu-3.csv)
are retained, including reversals. These CPU samples predate the carrier
fix, which is not on the timed paths. The first two also preceded the final-IA
withdrawal correction; the third used the corrected producer
`f8febb79`. That reply/transition is not exercised by these timing loops.
In each run, five rotated blocks use the three builds
followed by their reverse, ten samples per build per scenario. Each sample
is 500,000 iterations, warmed state, nanoseconds of process CPU divided
by iterations. Compare medians. A/A is the median of `abs(first/second - 1)`
over the five same-build pairs, shown as the largest across all builds
and all three runs for that scenario. Clocks and test setup are independent of
the synthetic times.

| Scenario | C -Os 1 / 2 / 3 | C -O3 1 / 2 / 3 | Rust -Os 1 / 2 / 3 | Max A/A | Checksum |
| --- | ---: | ---: | ---: | ---: | ---: |
| Duplicate RA, fixed time | 445.45 / 253.45 / 920.59 | 317.84 / 192.12 / 645.90 | 205.60 / 91.85 / 389.08 | 27.6% | 0 |
| Refresh, +60 s | 482.18 / 459.45 / 717.00 | 494.96 / 269.70 / 504.74 | 244.26 / 117.99 / 268.54 | 45.9% | 500,000 |
| Solicit, NA+PD | 1229.68 / 1320.06 / 3291.76 | 1118.84 / 832.16 / 2074.93 | 902.43 / 995.08 / 2012.24 | 60.5% | 64,500,000 B |
| RA, +10 s | 695.24 / 384.91 / 885.12 | 563.49 / 267.61 / 690.48 | 242.36 / 123.87 / 294.65 | 57.4% | 83,333 |
| Preference alternating, +60 s | 480.02 / 355.96 / 784.90 | 307.91 / 242.07 / 634.83 | 215.80 / 112.89 / 281.23 | 83.8% | 500,000 |
| RA + RDNSS + DNSSL, +10 s | 1290.42 / 989.07 / 975.72 | 1153.81 / 690.59 / 885.42 | 764.48 / 531.13 / 607.16 | 53.6% | 83,333 |

All RAs have 1,800 s router lifetime and 60 s holdoff. Checksums are change
counts except for total emitted Solicit bytes. They must match within
each workload; byte correctness is separate. Only the duplicate and 60 s
refresh have reductions larger than that conservative floor against **both**
C builds in all three runs. Against `-Os` alone, +10 s also clears it. Solicit
is **slower** than `-O3` in run 2 and faster in runs 1 and 3. Do not generalize
the direction of any sub-floor result. C `ra_process` includes a stubbed
receive, metadata copy and end-of-batch EAGAIN; Rust starts at the slice.
C's Solicit writer reaches a stubbed sendmsg/iovec walk; Rust ends at the
serialized buffer. Neither measures real syscalls. The Rust benchmark is a
release-profile test binary (unwinding allowed in tests), not the installed
panic-abort ELF. Even the above-floor deltas are **harness-path** results.
A sub-microsecond host saving at approximately one event per ten seconds
is not evidence of material router savings.

To check that the host results are not just scheduling noise, a separate
[SDK/QEMU instruction count](aarch64-instructions.csv) runs the same
synthetic loops in the AArch64 test binaries. It uses
`-one-insn-per-tb -d exec,nochain,strace` between the two process-CPU
clock syscalls. A fixed three-iteration AArch64 loop must first count
exactly nine instructions, including its second SVC. For each scenario
the counter accepts only a single executing thread within those markers,
checks independent work counts and requires the **same** positive increment
for 6 → 30 and 30 → 54 iterations. The difference cancels constant startup
and timing overhead; using a multiple of six preserves the refresh phase.

| Scenario, additional 24 iterations | SDK C -Os | SDK Rust | Fewer guest instructions |
| --- | ---: | ---: | ---: |
| Duplicate RA | 26,496 | 10,248 | 61.3% |
| Refresh, +60 s | 26,448 | 9,648 | 63.5% |
| Solicit, NA+PD | 78,024 | 57,168 | 26.7% |
| RA, +10 s | 26,412 | 10,216 | 61.3% |
| Preference alternating, +60 s | 26,568 | 8,952 | 66.3% |
| RA + RDNSS + DNSSL, +10 s | 67,044 | 40,048 | 40.3% |

The same C adapter costs above are still present. These counts include
loop bookkeeping; they do **not** isolate the parser. Counts are neither
cycles nor comparative latency, and do not resolve cache, memory, kernel,
hook or power costs. In particular fewer Solicit instructions do not
override the noisy and sometimes slower host result.

[Allocation measurements](allocations.csv) link-wrap application references
to malloc/calloc/realloc/posix_memalign/free separately from timing. In each
of the six cases, the warmed 9,000-minus-5,000-iteration delta was zero
requests/bytes/frees in **both** implementations. A synthetic one-allocation
control returned 4,000 requests, 64,000 B and 4,000 frees for both. This
is a tie, not evidence that the whole service allocates nothing. Private
libc allocations, setup, initial snapshots, child work, RSS/PSS and elapsed
lifetimes are not measured by this method.

The package measurements below use the carrier fix and the synchronized
platform from main `3394f738` (after #29). The v4 client, its adapter
and both decision records are retained; its binary is not in this APK.

| Filogic artifact | ELF B | XZ preset 6 B | SHA-256 of ELF |
| --- | ---: | ---: | --- |
| v0.4.1 dynamic C | 71,619 | 28,928 | `efab1718a2b4038d1e2d9b150bec9c8ebc9df29d4af423e956a24530e06893f2` |
| Static Rust, size-optimized with LTO | 524,384 | 223,412 | `1fa3af2a6e9e9bc28b341896162912d28d2da6b9731eb24e2ea5f58b6d4735ab` |

That is **+452,765 B raw, +194,484 B XZ**, not zero-cost. The dynamic
baseline also uses shared libraries. Standalone XZ is not a SquashFS
delta. Staging the sidecar costs extra: both executables and the selector
stay available, plus entry-point and transient staging space on selection.
Observed unsigned APK: 321,863 B, SHA-256
`ee34e0fcbe6ccf24da2f8a56a5f17387a476ba66987ab4dc94541b036dc5a55a`.
This is a research build identity, not a signed release. The activation
and recovery checks are performed **only in a disposable root**. APK
ownership and both installed scripts survive a restore followed by removal.
Host sh and v0.4.1 BusyBox ash under QEMU both passed five refusals,
two injected staging failures (copy and rename), switch/restore/idempotence
and CLI checks. The ash pass checks release applet symlinks and dispatches
all six external utilities through the release BusyBox with QEMU. This
retains the host kernel/filesystem, not an actual overlay or power loss.

### Safety and dependency budget

Applies [repository rules](../../RUST_GUIDELINES.md) M-STRONG-TYPES,
M-UNSAFE, M-FFI-TRANSLATES, M-MOCKABLE-SYSCALLS and M-HOTPATH. Business
code forbids unsafe. Reuse platform boundaries, rustix and owrt-ubus. The
only additional direct external library beyond rustix is `subtle 2.6.1`
without default features or transitive dependencies: fixed-size tag
comparison instead of a bespoke optimization-sensitive byte loop. It is
included in the reported ELF, not independently attributed. Use existing
MD5 only for the legacy interoperable algorithms; this is not a new
authentication design. No async runtime or external crypto provider.

For the eight registry names in Cargo.lock, manual name matching against
[RustSec snapshot](https://github.com/RustSec/advisory-db/tree/9af89d8dc6de67777f9d58b78106c8add835ea2b)
found RUSTSEC-2026-0486 for rustix; this lock uses its patched 1.1.6.
That inventory is not `cargo audit` or a guarantee of no advisories.
No optional application features; host and SDK configurations were both
built. Signal handlers, ioctls and Linux socket FFI are outside Miri's
supported target validation here; no Miri claim.

## Reproduction

Use an isolated, unprivileged x86-64 Linux CI environment per
[decision 0018](../../decisions/0018-canonical-build-host-ci.md), no
router, service or privileged sockets. Use the repository toolchain,
cached crates, SDK and primary source archives. Tested with rustc 1.100.1,
huacnlee/cargo 1.102.0, host GCC 14.2, SDK GCC 14.3, QEMU user 10.0.13,
Python 3, GNU tar + zstd, binutils, squashfs-tools and SDK apk 3.0.5.
Use executable scratch space and a non-tmpfs output directory for APK.
Run from the root of this checkout. Do not override Cargo target paths.

- `SOURCES`: absolute directory containing
  [OpenWrt source inputs](https://sources.openwrt.org/):
  `odhcp6c-2026.06.27~10a52220.tar.zst`,
  `libubox-2026.06.19~7dd12784.tar.zst` and
  `ubus-2026.06.28~24864e78.tar.zst`. The [harness](../../../tools/testsrc/odhcp6c/verify.py)
  verifies all three SHA-256 pins **before** extraction.
- `SDK`: absolute extracted Filogic staging_dir from
  [release inputs](../../../manifests/release-25.12.6.json),
  archive SHA-256 `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`.
  `QEMU`: absolute qemu-aarch64 executable. `OUT`: a new scratch directory.
- `V`: absolute path to the unpacked v0.4.1 AX3000T root including its
  original APK DB. If needed, create it from the
  [release](https://github.com/WenliangCao/owrt-rs/releases/tag/v0.4.1)
  sysupgrade file `IMAGE` with the [#23 extraction](../rewrite-discovery/reproduce.md):

```sh
set -eu
mkdir -p "$OUT"
printf '%s  %s\n' e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38 "$IMAGE" | sha256sum -c -
tar -xOf "$IMAGE" sysupgrade-xiaomi_mi-router-ax3000t/root > "$OUT/root.sq"
V="$OUT/v041"
unsquashfs -processors 1 -no-xattrs -no-progress -excludes -d "$V" "$OUT/root.sq" dev/console
```

On the host (no `CARGO_BUILD_TARGET` set), the single `verify.py --bench`
invocation performs the two optimized C comparisons, CPU experiment and
candidate CLI check. Keep all runs; timing is not a golden hash.
`report.py` independently checks complete blocks, order, workload counts,
checksums and recalculates the medians and cross-run floor. Truncating a
run, altering an order cell or changing a checksum was rejected.

```sh
set -eu
cargo -V | grep huacnlee/cargo
mkdir -p "$OUT"
p=tools/testsrc/odhcp6c
c=components/odhcp6c/Cargo.toml
m=components/platform/Cargo.toml
sh tools/cargo.sh test --locked --manifest-path "$c"
sh tools/cargo.sh test --locked --lib --manifest-path "$m" odhcp6c::
for crate in "$c" "$m"; do
    sh tools/cargo.sh clippy --locked --all-targets --manifest-path "$crate" -- -D warnings
done
python3 -B "$p/ledger.py" "$SOURCES"
python3 -B "$p/verify.py" "$SOURCES" --bench "$OUT/cpu-1.csv"
python3 -B "$p/verify.py" "$SOURCES" --bench "$OUT/cpu-2.csv"
python3 -B "$p/verify.py" "$SOURCES" --bench "$OUT/cpu-3.csv"
python3 -B "$p/report.py" "$OUT"/cpu-*.csv
python3 -B "$p/report.py" docs/reviews/odhcp6c/host-cpu-*.csv
python3 -B "$p/allocations.py" "$SOURCES" > "$OUT/allocations.csv"
diff -u docs/reviews/odhcp6c/allocations.csv "$OUT/allocations.csv"
```

For the optional generated callback replay, `EVENTS` must be a clean,
trusted, separate checkout of **fe303505521cd3e75e19c18f076c99200042c306**
with the ancestors checked by that revision's harness. Use a short
executable temporary directory, `busybox` and `qemu-aarch64` in PATH.
`U` is the directory named `libubox` extracted from the source archive.
The export file must not already exist. The script reuses the other PR's
pinned helper, relocated fixtures, recorder and observer build; it never
invokes the real client or connects to a broker.

```sh
python3 -B "$p/verify.py" "$SOURCES" --withdrawal-output "$OUT/withdrawal.projection"
python3 -IB "$p/events.py" --consumer "$EVENTS" --projection "$OUT/withdrawal.projection" \
    --release "$V" --staging "$SDK" --libubox "$U"
```

SDK in a subshell continuing the above. The stock platform signal test
normally re-execs its own executable. On this host, without binfmt,
that nested ARM exec failed with `Exec format error`. Instead use the
same exact isolated child test in its own QEMU invocation. No handler,
pipe saturation, errno, delivery or latch assertion is disabled. This
checks the child logic, not the QEMU-to-QEMU re-exec.

```sh
(
    set -eu
    export SDK STAGING_DIR="$SDK" STAGING_DIR_HOST="$SDK/host"
    toolchain=$(realpath "$SDK"/toolchain-aarch64_*)
    export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$toolchain/bin/aarch64-openwrt-linux-musl-gcc"
    export CC_aarch64_unknown_linux_musl="$CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"
    export AR_aarch64_unknown_linux_musl="$toolchain/bin/aarch64-openwrt-linux-musl-ar"
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER="$QEMU" QEMU_LD_PREFIX="$toolchain"
    sh tools/cargo.sh test --locked --manifest-path "$c"
    sh tools/cargo.sh test --locked --lib --manifest-path "$m" odhcp6c::tests::ancillary_frames -- --exact
    sig=odhcp6c::tests::saturated_pipe_preserves_all_events
    OWRT_PLATFORM_SIGNAL_TEST="$sig" sh tools/cargo.sh test --locked --lib --manifest-path "$m" "$sig" -- --exact --test-threads 1
    for crate in "$c" "$m"; do
        sh tools/cargo.sh clippy --locked --all-targets --manifest-path "$crate" -- -D warnings
    done
    python3 -B "$p/verify.py" "$SOURCES" --target --stock "$V"
    python3 -B "$p/instructions.py" "$SOURCES" > "$OUT/aarch64-instructions.csv"
    diff -u docs/reviews/odhcp6c/aarch64-instructions.csv "$OUT/aarch64-instructions.csv"
    export STOCK_ROOT="$V" SOURCE_DATE_EPOCH=1797183449
    sh packaging/odhcp6c/build.sh "$OUT"
    python3 -B "$p/package.py" "$V" "$OUT/owrt-native-odhcp6c-0.1.0-r1.apk"
)
```

See [device-only acceptance D1–D3](coverage.md) before considering any
deployment. SDK/QEMU demonstrates ABI and behavior for these isolated
paths, not kernel integration, actual device speed, signed image fit,
WAN reachability or unattended recovery.
