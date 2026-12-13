# udhcpc: native DHCPv4 for the AX3000T OpenWrt profile

**Ready for an independent code review. Not a request to activate, merge or
flash.** The opt-in package replaces the `udhcpc` invocation of OpenWrt
25.12.6 / BusyBox 1.37.0-r6, not BusyBox itself. It has a real Linux adapter;
there is no simulation switch in the production binary. The default firmware,
other applets, C fallback, netifd scripts and callback programs are unchanged.

- [Decision 0038: explicit compatibility differences and their rationale](../../decisions/0038-udhcpc-native.md)
- [Function and execution-path ledger; proof bounds and exclusions](coverage.md)
- [Build, select and revert the two APKs in an offline staging root](../../../packaging/openwrt/owrt-udhcpc/README.md)
- [Preregistered cost model](plan.md) · [client](../../../components/udhcpc/src/client.rs) ·
  [wire format](../../../components/udhcpc/src/wire.rs) · [replay tools](../../../tools/udhcpc/)

## Ownership and prior work

Base `f8b886f8a34421997fbf03138969d5a194caacb0` includes all three inputs:

1. [#23 R4](../rewrite-discovery/candidates.md) identified process and message
   work **downstream** of the client. We keep the synchronous `-s` boundary.
2. [#26 D1 and R4](../ax3000t-field/RESULTS.md): 13 IPv4 renewals in a
   400-second observation triggered no steering. Child CPU was 1.33–1.44 ms/s
   over 24 windows. Those observations motivate a 60-second lease and a
   30-second renewal cadence; they are neither this client's CPU nor savings.
3. [#28](../roadmap-execution/README.md) measured callback variants and checked
   their effects. Its mixed-script oracle is not coverage of a DHCP client.
   No helper, fork, ubus or netifd savings are credited here.

The CLI validates local settings once. The codec validates external packets
before handing a borrowed view to the owner. A fixed index points into the
original packet; only repeated options need a joined value. One event loop
owns the active identity, transaction, deadlines, lease and receiver. There
is no second client process, timer task, worker queue, database or IPC schema.
`Host` separates time and external effects from the state transitions. Safe
domain code and the Linux adapter use std, existing rustix and owrt-platform.
Process detachment is isolated in the binary entry; platform-specific ABI
operations and process-wide signal handling stay in the platform crate.

The [shared v1 contract](https://github.com/WenliangCao/owrt-rs/blob/ae2464596fffa0a02ff563c5a98eb37a65b490e6/docs/contracts/wan-dhcp-events.md)
is the process ABI, not a Rust library dependency. Both this client and the
parallel DHCPv6 client keep their own protocol states and pass action, device,
options and inherited configuration to the selected script. The IPv4 event
owner handles the default `/lib/netifd/dhcp.script` and its fallback. A custom
`-s` is not intercepted. This works independently of the event branch.

The [24-field output](../../../components/udhcpc/src/wan.env) is checked against
the C oracle at bind and four renewals. It is byte-identical to the
[consumer fixture](https://github.com/WenliangCao/owrt-rs/blob/3e4205809289da3eae35ad13235a8f840887d9fb/tools/wan-events/v4-producer.env)
(blob `32b49bfe159cad634a4715948fb2b87575de1184`). The event owner reports
that adding `INTERFACE=wan ZONE=wan IFACE6RD=1 CUSTOMROUTES=192.0.2.0/24`
gave identical ordered 1,360 B `notify_proto` then 232 B `add_dynamic`
records from the release script and host/SDK Rust consumers. The [consumer's recorded row](https://github.com/WenliangCao/owrt-rs/blob/537fafe34b6afe9e4af3e20459bdba9b622516af/docs/reviews/wan-dhcp-events/replay.csv)
is `4,producer,bound,native`, two calls, aggregate SHA-256
`bc192ed7812840c16dbefc462b829ce8ecf73054ae9d5a6c12fcd1519484df5c`.
This is a
**separate snapshot replay**, not a client-to-router run. To repeat on that
consumer commit, use `python3 -IB tools/wan-events/run.py --producers-only
--release "$V" --libubox "$LIBUBOX" --staging "$SDK/staging_dir" --output NEW_DIR`
with its pinned inputs; see `producers.csv`. These inputs are not needed here.

## Differential and regression evidence

| Check | Result | What it covers |
|---|---:|---|
| [Host](host.json), [Filogic SDK/QEMU](sdk.json), each | 101/101 cases; 325 sends; 284 callbacks | real main-loop, CLI, serializer, option and environment semantics inside offline adapters |
| No projected exceptions | 68/101 | same ordered effects after sorting environment keys and independently validating raw checksums |
| Explicit differences | 100 XIDs; 3 `secs` values | exact per-frame deterministic draws and elapsed times, not an ignored field |
| Comparator controls | 15/15 rejected on each architecture | missing repeat, reordering, duplicate key, path, value, action, clock, destination, XID, body, IPv4 sum, UDP sum, elapsed seconds, unregistered exception and incomplete clock vector |
| Client tests | host 28 + 1 CLI; AArch64 27 | host-only real custom script with spaces and exit 17; AArch64 CLI probed separately via packaged binary |
| Platform signals | 1 each | real ordered USR1/USR2 and TERM under full pipe; same inner test, not a double count of the host isolation wrapper |
| Build gates | 13 rust-check tests; SDK ABI assertions; fmt and Clippy | host client/platform/tools; AArch64 client/platform Clippy |

The digest over the ordered case name, argv, both input traces, both raw
effect logs and expected exit status is identical on host and target ISA:
`f39f8809d899c5bb1f951acbb1f187b8b53fef75e2168950d9cb6ba228a63104`.
The checker independently verifies each result code and requires exceptions
to occur. In particular, `b-trumps-n` frames 3 and 4 reset 29 → 0 seconds,
and `release-at-exit` frame 2 resets 5 → 0 (zero-based). The new client
refreshes XID on a new renewal or release, **not** on a SELECT retransmission.
A different number, position or value is not accepted. The C NAK sleep and
Rust interruptible deadline use different trace steps at the same observed
time. Hook variables are byte values compared by key; the order of the
environment block itself is not a contract.

The source oracle is the OpenWrt-patched single applet with the selected
release knobs, `-Os -flto`, not the full published multicall binary. Both
sides enter through argv. The C harness replaces clock, entropy, interface,
signals, socket and child operations at build time, retaining the actual
client logic, send serialization and script environment creation. The Rust
harness substitutes only `system.rs` in a scratch copy. Incoming fixtures
start at the BOOTP body, not the NIC. Raw receive framing and checksum
metadata are tested separately. The production binary and APK do not link
either adapter. These comparisons do **not** test actual DHCP delivery.

In addition to the ledger's bounded 4,096 event words and 4,096 generated
TLV sequences, regression cases include: an ifindex change concurrent with a
wake from Released; a PID file whose current content belongs to a successor;
and repeated numeric `-x6:…`, which must not accidentally borrow the named
DNS list's concatenation rules. Other cases include 120 consecutive renewals,
stale replies, fractional deadlines, link replacement and failure injection.
Finite exploration is not an unbounded convergence proof.

### Falsifying the first revision

The [independent review](https://github.com/WenliangCao/owrt-rs/pull/29#issuecomment-7678174959)
and the author reproduced an early withdrawal at `3db0c9a4`. With no
option 54 (or an explicit zero), the destination must be broadcast. The
first revision treated that as a transition to Rebind, spending a rebind
attempt too early and ignoring a second manual renew. Now the destination
only determines the receiver and sender. Renew still owns the initial
request; an unsuccessful send goes through the same lease-budget decision
as a missing reply, but without charging a timeout.

Ten new differential cases fail against that revision: each of absent and
zero server ID, crossed with the following five scenarios. The independent
Rust monitor also checks the active address, XID continuity and callbacks.

| Scenario | Patched C and corrected Rust, seconds after bind |
|---|---|
| 60 s, first replies lost | Renew at 30; Rebind at 33, 36 and 39; an ACK at 39 still produces `renew` rather than `deconfig` |
| 60 s, first send failed | failed Renew at 30; Rebind immediately at 30, then 33 and 36 |
| 3,600 s, lost reply | 1,800 then 2,701 (the first wait consumed three seconds) |
| 3,600 s, first send failed | 1,800 then 2,700 (no wait) |
| two consecutive USR1 | first sends a broadcast Renew; second deconfigures, starts discovery and can bind again |

For the negative run, point `OLD` at an independent checkout of
`3db0c9a4fd55638b21e9d4c6a378433bfb23bb8e`, run the current reproduction
below, then run these commands from the **current** checkout. The second
command must exit nonzero and report ten differences:

```sh
(cd "$OLD" && CARGO_NET_OFFLINE=true python3 -B tools/udhcpc/build_replay.py "$SCRATCH/old-client")
python3 -B tools/udhcpc/differential.py "$SCRATCH/replay/host-c/udhcpc" "$SCRATCH/old-client/udhcpc/target/release/udhcpc-rs"
```

Two additional checker mutations initially slipped through: changing the
case name while retaining its XID exception flag, or keeping only one of
the two required `b-trumps-n` elapsed-time resets. The verifier now requires
a registered vector, every specified position and every named case. Both
mutations are included in the 15 rejected controls.

A separate [whole-second monitor](../../../tools/udhcpc/renew_boundary.py)
crosses leases 58…69 s with known, absent and zero server IDs, and a local
failure versus a missing reply. It checks the next two request times and
destinations against arithmetic independent of the client, exact XID draws,
and C/Rust effect equality. All 72 host pairs passed, including residual
budgets 29, 30 and 31 seconds. This overlaps the main corpus; do not sum
these counts. After the normal build:

```sh
python3 -BOO tools/udhcpc/renew_boundary.py "$SCRATCH/replay"
```

## Cost and trade-offs

[First sample](bench.json) and [independent repeat](bench-repeat.json) on
the same shared Linux x86_64 host. Entries below are **client replay process
CPU**, not wall latency, a real A53 measurement or a whole-system speedup.

| Workload, keys; renewals/process | C → Rust median µs, run 1 | paired change / floor | C → Rust median µs, run 2 | paired change / floor |
|---|---:|---:|---:|---:|
| basic, 9; 16,000 | 28.14 → 12.49 | −56.24% / 13.84% | 27.97 → 11.46 | −54.51% / 16.46% |
| WAN, 24; 8,000 | 115.07 → 35.07 | −69.60% / 5.61% | 109.72 → 34.81 | −68.04% / 9.69% |
| 80 opaque options, 85; 2,500 | 473.80 → 90.05 | −81.39% / 14.98% | 449.92 → 92.50 | −80.80% / 6.93% |

Each run warms both binaries, pins one logical CPU and records seven
C/Rust/Rust/C blocks per workload. The CPU metric is the change in
`RUSAGE_CHILDREN` user + system time divided by renewals. Paired change
is the median of `100 × ((B1+B2)/(A1+A2) − 1)`, not the ratio of pooled
medians. The floor is max(5%, median absolute C/C change, median absolute
Rust/Rust change). Counters check the final simulated time, total sends,
hooks and variable count on every run. Results clear the floor in both
samples, but background contention on this shared host
precludes ranking workloads or extrapolating cycles. The measurement
includes process setup, adapter overhead, formatting and constructing a
Command vs installing and releasing C's environment. No live sockets,
logging, hook execution, kernel networking or downstream consumers are timed.

| Per renewal | linked allocation calls C → Rust | requested bytes C → Rust |
|---|---:|---:|
| basic | 25 → 26 | 588 → 848 |
| WAN | 75 → 61 | 2,029 → 3,079 |
| opaque | 254 → 190 | 4,385 → 8,059 |

Separately linked `malloc/calloc/realloc` counters subtract the 0-renewal
run and require equal increments for 0→N and N→2N. They omit hidden libc
calls and are not live memory. JSON rows hold calls, requested bytes, RSS,
PSS and VmHWM (last three in KiB), sampled at exit. At 8,000 WAN renewals,
RSS/PSS/high water were 812/179/820 → 1,072/431/1,076 in run 1 and
808/169/816 → 1,080/436/1,084 in run 2. **More bytes requested and more
resident memory**, even where directly counted calls decrease. These
different linked replay executables are not a device RAM estimate.

[Package evidence](package.json): a 502,635 B stripped target executable,
270,310 B base APK and 813 B selector. In this run (umask 022) a fixed-time XZ
repack of the public root including APK metadata changed 10,206,456 → 10,418,836 B (**+212,380 B**).
Do not add APK sizes to that delta. It is an observation, not an exact
size gate or a signed image. Permission and package metadata can move it. The
staged inventory changed 165 → 166 → 167 → 166 → 165. Both staged APK
transactions and the release's alternatives function were exercised;
package maintainer scripts were not. QEMU executed the selected program's
help and rejected configuration; the BusyBox and script hashes survived.

The staged executable matches [0017](../../decisions/0017-release-profile-opt3-static.md):
ELF64 little-endian AArch64 EXEC, no program interpreter or dynamic section.
The original BusyBox still needs libc and libgcc_s; no library eviction
is assumed. To inspect after the SDK build, with a new scratch directory:

```sh
mkdir "$WORK/check-elf"
"$SDK/staging_dir/host/bin/apk" extract --allow-untrusted --no-chown \
  --destination "$WORK/check-elf" "$SDK/bin/packages/aarch64_cortex-a53/base/owrt-udhcpc-0.1.0-r1.apk"
readelf -h -l -d "$WORK/check-elf/usr/sbin/udhcpc-rs"
```

The measured footprint and small expected event frequency are reasons to
leave activation optional.

## Reproduction on a Linux build host

Use Python 3.12, standard BusyBox and OpenWrt SDK prerequisites, a writable
space-free scratch parent, cached Cargo dependencies and the repository
toolchain. Recorded: GCC 14.2.0, rustc 1.100.1, huacnlee/cargo 0.103.0-1
(Cargo 1.102.0), Filogic GCC 14.3.0 and qemu-aarch64 10.0.13. Put the latter
on PATH. Set `SDK` to the **extracted SDK root**, not `staging_dir`; see
the [pinned SDK and package commands](../../../packaging/openwrt/owrt-udhcpc/README.md).
The source archives are checked by SHA-256 before extraction:

- `BB`: [BusyBox 1.37.0](https://busybox.net/downloads/busybox-1.37.0.tar.bz2)
  `3311dff32e746499f4df0d5df04d7eb396382d7e108bb9250e7b519b837043a4`
- `OW`: [OpenWrt v25.12.6](https://codeload.github.com/openwrt/openwrt/tar.gz/refs/tags/v25.12.6)
  `f5ff8258572a82df960470608ceb025655a42bc94b8e7e2a77a4373db46263d9`

Run from the repository root without a Cargo target override. This single
command rebuilds both oracles and runs host/guest comparisons, controls
and host measurements. Use a new output directory name for each sample.
The SDK and sources are local input files, not selected from a network.

```sh
CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 python3 -B tools/udhcpc/verify.py "$BB" "$OW" "$SCRATCH/replay" --sdk "$SDK" --bench
```

Compare `host.json` and `sdk.json` with the corresponding records here.
Timing, RSS and build paths are not content-addressed expectations. For
the production tests and gates:

```sh
set -eu
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0
for m in components/udhcpc/Cargo.toml components/platform/Cargo.toml tools/owrt-tools/Cargo.toml; do
  sh tools/cargo.sh fmt --manifest-path "$m" --check
  sh tools/cargo.sh clippy --locked --manifest-path "$m" --all-targets -- -D warnings
done
sh tools/cargo.sh test --locked --manifest-path components/udhcpc/Cargo.toml
sh tools/cargo.sh test --locked --manifest-path components/platform/Cargo.toml --lib udhcpc
sh tools/cargo.sh test --locked --manifest-path tools/owrt-tools/Cargo.toml -- rust_check::
(
  export STAGING_DIR="$SDK/staging_dir"
  SDK="$STAGING_DIR" sh tools/check_abi.sh
  export QEMU_LD_PREFIX=$(realpath "$STAGING_DIR"/toolchain-aarch64_cortex-a53*_musl)
  export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$QEMU_LD_PREFIX/bin/aarch64-openwrt-linux-musl-gcc"
  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER=qemu-aarch64
  sh tools/cargo.sh test --locked --manifest-path components/udhcpc/Cargo.toml
  OWRT_PLATFORM_SIGNAL_TEST=udhcpc::tests::ordered_renew_release_and_saturated_shutdown \
    sh tools/cargo.sh test --locked --manifest-path components/platform/Cargo.toml --lib udhcpc
  for m in components/udhcpc/Cargo.toml components/platform/Cargo.toml; do
    sh tools/cargo.sh clippy --locked --manifest-path "$m" --all-targets -- -D warnings
  done
)
```

## Separate acceptance gate: not run, no deployment authorization

No live interface, lease server, real WAN, target kernel or physical router
was used. Before any operational adoption, require a separately authorized
maintenance window, an independent recovery route and the repository release
and device safeguards. Validate real package script ordering and PATH under
netifd, boot/procd supervision, detach and PID handling, permissions and
syslog; interface and VLAN identity, UDP source selection, raw receive,
offload metadata and actual lease/relay interoperability; short renewals
across link and process interruptions, inherited user hooks and recovery
with both callback implementations. Verify rollback and compare against
stock on-device CPU, wakeups, PSS/peak, long-run growth, flash, availability
and tail latency. Do not infer those results from QEMU or the host samples.
