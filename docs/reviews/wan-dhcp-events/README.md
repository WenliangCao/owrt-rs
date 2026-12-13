# WAN DHCP callbacks in Rust · opt-in

Both stock callback names can now select the same Rust **netifd**
executable. The scripts' business logic is implemented in
[wan](../../../components/netifd/src/wan/mod.rs), not a process calling
other scripts for individual fields. No new daemon, executable, Cargo
dependency, client change, background task or cross-event cache. **Keep the
feature off by default.** The offline results below are encouraging; they
are not a new qualified release or a device-level performance verdict.

[Contract v1](../../contracts/wan-dhcp-events.md) ·
[Decision and intentional differences](../../decisions/0036-wan-dhcp-events.md) ·
[Coverage ledger](COVERAGE.md) · [One-command reproduction](REPRODUCE.md) ·
[Physical acceptance, not run](HARDWARE.md)

## Why this scope

* [#23](https://github.com/WenliangCao/owrt-rs/pull/23), `3efe074e`:
  32 RA routes × 4 sources produced 128 rows, a 45,130-byte jshn
  environment and 17,077-byte JSON document. Even an interface with no
  tunnel can issue a zone lookup. Avoid building intermediate documents,
  unnecessary lookups and repeated pairwise scans. The required output
  cross product cannot be elided.
* [#26](../ax3000t-field/RESULTS.md), `072fe107`: 42 RA scripts in 400 s
  led to four steering events. Thirteen v4 renewals led to none. After
  the owner's holdoff change the two 180 s windows showed 0.89/0.94 ms/s
  of reaped odhcp6c **child** CPU. Earlier udhcpc child figures were
  1.33–1.44 ms/s. These are exposures in different measurements, not
  addable savings. This PR changes neither holdoff nor downstream policy.
* [#28](../roadmap-execution/README.md), `c7add325`: reviewed and pinned
  before benchmarking, still open at [contract publication](https://github.com/WenliangCao/owrt-rs/commit/ae2464596fffa0a02ff563c5a98eb37a65b490e6).
  The isolated stock/minimal/planner rerun reproduced its
  [47-row CSV](../roadmap-execution/data/wan.csv) (SHA-256
  `360d43f0f3e453b17a024602db0ba64dcac9c8430c660db90d0bd7209a492ff3`):
  44 matches and three deliberate declines (extend, ND and fake route).
  The standalone 462,936-byte planner is not the shipping implementation.
  All three PRs are in this branch's integrated baseline
  `f8b886f8a34421997fbf03138969d5a194caacb0`. Reuse #28's netifd,
  fixtures, competing shell edits, C oracle and handler projection; no
  duplicate route/resolver change or credit for its benefits.

## The boundary that matters

The same kernel script exec now passes `--wan-event`, callback path and
the client's arguments to netifd. Dispatch precedes the daemon option
parser. The callback has its **own process lifetime**, not the daemon's
poll loop. Validate the entire event first, including dynamic possibilities.
Only then consume a typed `Plan` once. A new client event, even with
identical bytes, must still refresh the lease. A lost ACK is **not** a
reason to run the stock transaction after publication.

The Rust path emits ordered blobmsg fields directly. It indexes textual
identity, preserving DHCP repeats and source order, adds source-selected
routes directly to the destination buffer and computes the device IAID
only when relevant. MAP offers, DS-Lite, 464XLAT and 6rd are different
variants; derive signatures and query the effective firewall zone only
when required. An inline MAP candidate made Clippy report a ≥392-byte
v6 variant versus ≥177-byte v4. Box only the rare MAP offer, not all events.
The only remaining ordinary external lookup is `/sbin/fw3` when a
dynamic request actually needs an inferred zone.

**Counterexample resolved:** in `extend-then-fake`, `EXTENDPREFIX=1`,
`FAKE_ROUTES=1`, no PD, RA addresses or RA DNS, server `fe80::1`, two
addresses `2001:db8:3::b/64,40,120 2001:db8:4::a/64,80,240` and a single
direct `2001:db8:3::/64,,120,1`. Testing for fake-route eligibility only
at entry produced 452 bytes and no default. The release produced 756:
extending the first address removes the last direct route, so the **next**
address seeds a default with lifetime 240 for both sources. The fix tracks
the remaining direct keys and consumes the pending server at the right
lease. See [the transition](../../../components/netifd/src/wan/v6.rs),
the 256-sequence model and the `fake` mutation.

## What was run

Callback implementation `4188fab5b41ac040b07aaf3da2f432f2ff9fddcc`. See the
[ledger](COVERAGE.md) for precise denominators and excluded paths.

* [110 script transactions](replay.csv) compared against released
  AArch64 BusyBox, jshn and C libblobmsg_json. Run on x86-64 by actual
  shebang and on SDK musl via QEMU with explicit interpreter arguments.
  96 take the native entrance (including two missing-action errors);
  14 deliberately exec stock. Of 155 messages, 126 (188,012 bytes) came
  directly from Rust. All 47 old inputs now run natively and
  preserve their ordered wire fingerprints. Also checked process status,
  hook visibility, ND file contents, method, order and the limited
  diagnostic/zone exceptions in the decision. Static sibling producer
  envelopes: v4 bound 1,592 B, v6 bound 628 B, two publications each.
  No live DHCP clients in this comparison.
* Of 155 publications, 96 link-up inputs generate 576 [handler steps](handler.csv)
  per target; check 31 withdrawals and 28 dynamic requests separately.
  [Unnamed socket pairs](transport.csv) verify the real LOOKUP/INVOKE
  framing and single attempt on success, permission failure and no ACK:
  465 trials per target. [38 failure/admission cases](faults.csv) across
  the two targets; [nine assertion-killed mutants plus one compiler
  control](mutations.csv). No setup of a running service or physical link.
* 10 targeted tests on each architecture including finite models;
  feature-on all-target Clippy and formatting. Five applet smokes on
  uninstrumented SDK ELF. The host native-image filter passed 26 tests
  with two ignored; the offline owner/backup pair test was then selected
  explicitly and passed against the pinned installed APK database.
  Extending this check through offline trial-archive creation exposed
  the old `expected two integration files` guard. The public and internal
  manifests now carry the same selector. A missing selector or reversed,
  rehashed callback pair fails; the complete synthetic trial succeeds.
  This builds a disposable archive, not a deployment window.
  Broader local feature-on netifd run: 228 passed; the existing wireless
  retry listener test failed with `UnixListener::bind` EPERM, also reproduced
  on #28. No skip or relaxation of this test. On GitHub Actions
  [49151506107](https://github.com/WenliangCao/owrt-rs/actions/runs/49151506107)
  both the default and all-feature netifd suites passed 229/229.
* The release BusyBox `pidof netifd` sees both callbacks and the daemon.
  The observation gate now requires the single service process, not
  just a PID with matching ELF bytes. [Controls and boundaries](COVERAGE.md#process-identity).

## What the measurements mean

Before measurement the hypothesis was zero helper image starts on ordinary
native callbacks versus five for v4 renew and four for v6 RA (excluding the
CLI), >20% host CPU reduction versus both controls, and a 20–70 KiB
compressed cost. The floor is the largest of 10 µs, 10% of the baseline
median and its within-block A/A median separation. A gain below it is
unresolved. This is a noise check, not a significance test.

**Controls.** Stock is released shell logic. Minimal is #28's sourced v4
calculator inside the original command substitution without external
basename; v6 conditionally computes IAID and indexes direct destinations
as text. Neither is used as a substitute for the real fallback. Timings
run host BusyBox ash and a C jshn from the pinned libubox source against
the release-mode Rust observer. Each host arm's outputs must match the
guest oracle before timing. Paths relocate to private fixtures. Stop at
the publish boundary: the shell's ubus CLI is a recording function,
the Rust connection a recorder including its failure checks; trace writes
go to `/dev/null`. This counts neither actual bus transport nor application
of the request. Recording costs differ. Logs, file paths, the shared CI
host and its virtualisation all affect timings. Do not extrapolate the
absolute values to the router.

**Design.** Seven cases × three arms × six mirrored blocks × two appearances
× three samples = [756 timing observations without the allocator counter](profiles.csv).
Use all six arm permutations followed by their reverse within each block.
A small C parent uses fork/exec, monotonic time and wait4. CPU includes
waited descendants. The paired saving is the median of six differences,
each comparing the midpoint of the two leg medians to native in that
block. A/A uses the absolute difference of those leg medians within each
arm. See [exact medians, CPU p95, wall, faults, context switches, A/A and
floors](profile-summary.csv).

Values are **stock / minimal / native** medians, except for the two paired
comparisons (stock then minimal), all per callback. The paired differences
are not differences of column medians.

| Case | CPU ms | Saving > floor ms | Max RSS KiB | Allocator calls | Helpers |
|---|---:|---:|---:|---:|---:|
| v4-renew | 78.87 / 45.92 / 6.94 | 78.63 > 25.96 ; 36.54 > 13.11 | 1568 / 1552 / 1608 | 3783 / 3604 / 62 | 5 / 1 / 0 |
| v6-bound | 80.76 / 56.90 / 6.77 | 74.18 > 16.91 ; 49.24 > 17.47 | 1600 / 1600 / 1736 | 4083 / 4063 / 69 | 5 / 3 / 0 |
| v6-ra-updated | 75.99 / 50.48 / 8.57 | 74.83 > 20.71 ; 46.66 > 7.07 | 1568 / 1568 / 1672 | 3631 / 3609 / 67 | 4 / 2 / 0 |
| v6-ra-empty | 22.59 / 21.50 / 6.44 | 13.54 > 7.70 ; 14.51 > 9.91 | 1470 / 1456 / 1480 | 1027 / 1028 / 46 | 0 / 0 / 0 |
| v6-all-32x4 | 700.74 / 556.90 / 13.30 | 681.89 > 138.65 ; 543.63 > 105.06 | 1760 / 1782 / 1608 | 61208 / 55204 / 77 | 4 / 2 / 0 |
| v4-producer | 163.60 / 94.96 / 9.76 | 163.59 > 39.93 ; 89.36 > 16.18 | 1566 / 1558 / 1672 | 8379 / 8069 / 112 | 8 / 2 / 0 |
| v6-uninstalled | 148.95 / 88.41 / 13.63 | 126.32 > 66.80 ; 70.09 > 12.97 | 1568 / 1612 / 1672 | 3783 / 3760 / 72 | 5 / 3 / 0 |

Native v4 renew used 91.2% less median pre-transport CPU than stock and
84.9% less than minimal; v6 RA used 88.7% and 83.0% less. All seven
paired comparisons against each control exceeded the stated floor in this
sample. A/A spreads reached 138.65 ms; absolute latency remains very noisy.

**Memory trade-off:** the median largest per-process high-water RSS
**rose** in six of seven rows, by up to 136 KiB vs stock. It fell 152 KiB
only for the dense RA row. These are descriptive observations; they
are neither simultaneous process-tree peaks nor PSS. Fewer allocations
do not establish less physical memory use. The [separate allocation
counter](allocations.csv) uses three runs per arm and case (63 total).
It counts glibc malloc/calloc/realloc calls and cumulative requested bytes
after constructor startup in the callback and its helper images. It
does not measure libc-internal calls, mappings, live heap or target musl
allocation. Helper starts exclude the callback and fork-only subshells.
For v6 RA the requested totals were 965,831 / 882,373 / 40,597 B. The
dense fixture was 41,349,069 / 40,828,579 / 85,451 B. Instrumentation is
not loaded for CPU or RSS measurements.

## Flash and process costs

[Guest syscall observations](guest.csv) count the original QEMU guest
and guest forks until exec, not a recursive process census. For v4 renew,
clone/execve counts are 4/3 → 4/1 → 0/0 (stock → minimal → Rust);
for v6 RA 7/4 → 3/2 → 0/0. MAP-E with an inferred zone still shows
12/7 → 8/5 → 1/1. No-op RA has zero clones in all arms. The CLI itself
is outside this comparison. QEMU counts are not Cortex-A53 speedups.

[Size receipts](size.csv) use the 25.12.6 Filogic SDK, the core release
linker settings with remapped source paths, and the ImageBuilder's actual
SquashFS compressor (XZ preset 9 extreme, 256 KiB blocks, one worker,
no padding). Common extracted v0.4.1 root, no console node, fixed APK
database and release metadata. Main and minimal use the same main ELF.
Plain uses this branch without the feature; both branch builds include
the updated recovery tool. Native includes both shebang edits and
10,660 B of original scripts in recovery storage.

| Arm | netifd ELF B | SquashFS proxy B | Root delta vs main |
|---|---:|---:|---:|
| Main / stock | 1,147,072 | 10,219,592 | 0 |
| Minimal + calculator, no backups | 1,147,072 | 10,220,640 | +1,048 |
| Branch, feature off | 1,147,072 | 10,219,940 | +348 |
| Branch, native | 1,224,896 | 10,250,692 | +31,100 |

So the native ELF adds **77,824 B** and the compressed tree adds **30,752 B
over plain**, **30,052 B over minimal**. Main and plain are the same ELF
size, not the same hash. This is a paired compressed-tree proxy, not a
complete APK, FIT, UBI, upgrade footprint or flash-space guarantee. It
does not measure daemon PSS or additional instruction pages after boot.
A [fresh build in a different directory](size-repeat.csv) reproduced
the ELF sizes, not the digests. The measured native-minus-main delta was
+31,180 B there, 80 B above the first run. Neither set is a release pin.

## Integration and rollback

1. Keep the two existing client invocations and hooks. Build-time preview
   of the applet: `cargo build --locked --release --bins --features wan-events --manifest-path components/netifd/Cargo.toml`
   on an approved build host using the pinned toolchain. This alone
   **does not select** either callback.
2. In a separate reviewed candidate build, after normal image build,
   use `OPENWRT_VERSION=25.12.6 OWRT_CORE_INCLUDE_ODHCPD=1 OWRT_WAN_EVENTS=1 sh tools/ci_build_core.sh "$work"`.
   Use a **new**, distinct-version copy of
   [the native-eleven recipe](../../../packaging/image/native-25.12.6.json).
   Add a top-level `"wan_events": "netifd-v1"`; keep the 11 components and
   the two DNS integration inputs. Bind every required non-DNS
   `reference_elf_sha256`, including the feature-on netifd, to independently
   qualified builds of that source. Keep all frozen DNS, stock and source
   checks. Never paste the proxy hashes above into release acceptance.
3. Supply the reviewed recipe via `OWRT_NATIVE_SPEC` to
   `tools/ci_integrate_image.sh` and the same `--spec` to
   `native-apk-fixtures`. The [stager](../../../tools/owrt-tools/src/native_image/wan.rs)
   verifies both owners (netifd, odhcp6c), identities, executable modes,
   enabled ELF marker and resulting script hashes. It changes **only** the
   first line to `#!/sbin/netifd --wan-event` and records a four-file
   integration set. Use the resulting matching manifest and root in
   offline `native-trial-prepare`; the two-file legacy format cannot
   represent this candidate. Qualify through normal image verification,
   `native-image-check` with the APK and image inputs, and
   `native-package-reinstall-selftest` before requesting device approval.
   These privileged gates were not run in this x86-64 lab.
4. With a working interpreter, presence of `/etc/owrt-dhcp-stock` selects
   `exec /bin/sh SCRIPT ...` for a valid callback **before** side effects.
   The first line remains a comment to sh. Nontrivial hooks automatically
   select this whole transaction. Switch to stock and quiesce in-flight
   callbacks before editing any bodies or hooks; there is no hot-edit lock.
   A marker cannot fix a non-starting interpreter. The separate
   [recovery path](../../../packaging/image/owrt-recover-c) requires
   the matching 15-item stock set and restores the original callbacks
   from `/usr/libexec/owrt-stock/lib/netifd/` **before** the C interpreter
   replacement. Legacy 12/13-row sets remain valid only for their own
   layouts. Never mix a new callback with an old netifd.

Separate approval and [physical validation](HARDWARE.md) are still
required. No merge, installation, firmware transfer or deployment here.
