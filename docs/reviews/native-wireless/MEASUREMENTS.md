# Wireless control costs

[Method frozen before each experiment](PLAN.md) · [reproduce](REPRODUCE.md)
· [coverage](COVERAGE.md) · [dependencies](DEPENDENCIES.md)

**Scope:** isolated x86-64 Linux host diagnostics and AArch64 SDK/QEMU
compatibility. No router cycles, idle CPU, daemon PSS, first beacon,
association, throughput, radio power, flash wear or availability timings
are inferred. In particular a CPU percentage here is not a reduction in
system load. These trials share a host with other builds.

## 1. Work removed before measuring cycles

[effects.csv](data/effects.csv) counts the 124 accepted setups of the
frozen corpus, not weighted by deployment frequency. The other four
have explicit fail-closed outcomes. These are counts of the original
commands and calls compared to the new design's checked effects,
**not** a syscall trace of a running router.

| Action | Original | Native | What is still required |
|---|---:|---:|---|
| mac80211 handler process | 124 | 0 | A temporary worker per job |
| iw radio tuning commands | 376 | 0 | Direct kernel requests, private timed socket, capability dumps |
| wdev MAC request / configuration dispatcher | 117 / 133 | 0 / 0 | Derivation, reconciliation, state journal |
| Mesh probe | 6 | 4 | Probe remains external when mesh is present |
| Self-directed netifd ubus calls | 762 | 0 | Owner notifications and process watches |
| wpad configuration calls | 516 | 516 | Hostapd and supplicant own service state |
| Generated files in this cohort | 338 | 338 | A byte-equal file may avoid replacement, not confirmation by wpad |

There are also 13 direct frequency/join command intents on the tested
fresh direct-link paths. They are **not** another 13 savings; they are
inside the legacy wdev boundary and retained by native reconciliation.
The ordinary one-AP case has one handler, three iw tuning commands, one
MAC invocation, one wdev dispatch, six self calls and four wpad calls.
Do not add counts with different units or extrapolate to re-association.
An unchanged `network.reload` already avoided the handler.

## 2. Projection kernel

[profile.rs](../../../tools/wireless/profile.rs) compares the actual
pre-rewrite projection plus parse to the immutable typed projection.
Inputs and dump are identical. A separate serialization witness must match
byte-for-byte in every observation (315 B and 2,134 B respectively).
Discovery, bridge actions and external execution are not timed. No claim
that this is the full cost of either handler. One VIF vs four VIFs, one
VLAN and four stations per VIF in the dense case.

[Raw data](data/projection.csv). Four ABBA groups of 4,096 iterations
per observation, using process CPU separately from the wall/allocation
counter pass. Each floor observation is one million black-box reads.
Report medians. Noise is the median absolute paired relative difference
within an arm. Require the absolute relative CPU change to exceed **both**
10% and 3× the larger same-arm noise. No floor subtraction.

| Workload | Median CPU µs A → B | Noise A / B | CPU outcome | Alloc / realloc A → B | Requested bytes A → B |
|---|---:|---:|---|---:|---:|
| Single | 112.55 → 30.63 | 30.5 / 34.0% | unresolved (101.9% gate) | 181 / 65 → 32 / 2 | 11,262 → 2,211 |
| Dense | 896.78 → 120.65 | 14.4 / 18.2% | 86.5% lower (54.6% gate) | 1,331 / 497 → 214 / 5 | 94,020 → 11,385 |

The CPU floor was 21.65/9.93 ns; the arms did not resolve on the
same criterion. Allocation volume includes requested reallocations;
it is not live or peak heap. An earlier [dynamic-object alternative](data/dynamic-prototype.csv)
used 45/2 and 334/5 allocation/reallocation calls and requested 2,192
and 14,689 B. The typed design saves calls but requests **19 B more**
in the small case. The trials were not matched across prototype versions;
do not infer a CPU ranking between them.

## 3. Renderer diagnostic

Fresh processes include the pinned ucode interpreter built at `-Os` on
the host and an optimized Rust diagnostic ELF. Both use synthetic effects,
check rendered files and wpad arguments, and sample their own memory.
The Rust process includes a worker spawn, profile reads, schema validation
and a synthetic split dump. It is not a daemon boot. The interpreter is
checked against the published AArch64 program before timing. The hardware
and real service costs in [the plan](PLAN.md) are missing from both.
Use the same gate as above; CPU = child user + system time. The PSS/RSS
values below are medians of individual samples, not differences of real
working sets, and a sample taken before exit can miss later activity.

Historical sensitivity results, **before** the VHT policy correction:

* [First run](data/handler.csv): 6 cases × 8 ABBA groups = 192 fresh
  processes; all CPU differences unresolved. Even the empty floor had
  32.0% / 61.2% intra-arm noise. Do not select only favorable cases.
* [Replication](data/handler-replication.csv): eight independent fresh
  processes per observation (1,536 total), arithmetic mean per batch,
  then the same median and gate. A single floor A sample in group 2
  recorded 0.0 µs CPU and 3,179.4 µs elapsed. It remains in the raw
  records and the mean; no actual render yielded zero. The floor is
  unresolved. Neither trial qualifies a different binary.

| Case | CPU ms A → B | Threshold | Result for that replication | PSS KiB A → B |
|---|---:|---:|---|---:|
| Empty | 3.64 → 3.44 | 85.2% | unresolved | 474 → 695 |
| One AP | 52.78 → 7.61 | 64.9% | 85.6% lower | 1,845 → 1,825 |
| Three APs | 75.23 → 8.18 | 68.6% | 89.1% lower | 1,848 → 1,834 |
| AP + STA | 66.33 → 9.27 | 47.4% | 86.0% lower | 1,846 → 1,823 |
| Transition | 72.79 → 10.16 | 58.4% | 86.0% lower | 1,846 → 1,816 |
| Prior antenna token | 69.00 → 9.09 | 95.5% | unresolved | 1,834 → 1,823 |

The last case explicitly invokes setup with a prior token. It is **not**
the skipped unchanged reload. Empty PSS increased by 221 KiB; the small
differences in render PSS are not evidence of lower resident memory.
[QEMU launch samples](data/launch.csv) include emulation and harness
overhead: empty vs schema medians 402,544 / 609,778 child CPU µs. They
are an independent process floor, not a basis for a target speed ratio.

### Rechecks after independent corrections

The [beamforming-corrected pass](data/handler-corrected.csv) used the
source at `61309a7f`, the same six workloads and the preregistered
1,536-invocation plan. Only multi-AP (55.30 → 7.11 ms, 49.5% gate),
AP + STA (83.60 → 14.15 ms, 65.7%) and prior token (91.73 → 11.87 ms,
80.8%) cleared the CPU noise gate. One AP (57.61 → 7.92 ms, 110.9%),
transition (80.94 → 12.43 ms, 107.1%) and empty (5.85 → 4.14 ms, 74.7%)
were unresolved. Neither a large median gap nor a passing prior run is
enough. These are isolated host renders, not total system CPU.

The [final HE pass](data/handler-he.csv) on `735a3772` followed the
same protocol (1,536 fresh invocations; plan extension `b4db38e3`).
**No final render CPU result clears its noise threshold.** The gaps
below are observed medians only. In particular this experiment does
not establish a system speedup, and no further run was selected to
obtain a favorable outcome.

| Workload | CPU ms A → B | Same-code noise A / B | Required gap | VmHWM KiB A → B | PSS KiB A → B |
|---|---:|---:|---:|---:|---:|
| Empty | 2.85 → 2.42 | 20.0 / 19.4% | 59.9% | 1,164 → 1,300 | 478 → 748 |
| One AP | 40.45 → 5.77 | 40.7 / 45.7% | 137.0% | 2,604 → 2,444 | 1,849.5 → 1,769 |
| Three APs | 40.09 → 4.01 | 40.2 / 54.2% | 162.6% | 2,616 → 2,456 | 1,852 → 1,772 |
| AP + STA | 39.38 → 4.91 | 22.8 / 32.7% | 98.2% | 2,608 → 2,476 | 1,844 → 1,791 |
| Transition | 32.35 → 5.40 | 42.8 / 17.2% | 128.3% | 2,624 → 2,440 | 1,861 → 1,757 |
| Prior antenna token | 47.45 → 6.92 | 53.0 / 32.0% | 159.1% | 2,604 → 2,474 | 1,841 → 1,791 |

The empty diagnostic process costs an additional 270 KiB PSS. Even though
render samples have smaller PSS on B, the real change is from a temporary
interpreter to a larger resident daemon with a transient worker. That
trade-off requires time-aligned, whole-system measurements on the target.

## 4. Firmware comparison scope

A release-style cross-build and the same-compressor userspace comparison
are independent of the host data. The [builder](../../../tools/wireless/build.py)
pins the common baseline and measures default, native+fallback and an
intentionally nonfunctional sizing control. It also checks the combined
WAN + wireless ELF. No package is removable in the third, Rust-only
configuration: see the [eight solver results](data/packages.csv). The
sizing control omits **only** the stock applet backup; the shell body
still exists in the selected script. It is neither a third installable
candidate nor a measure of a removable APK.

The proxy holds the v0.4.1 release tree constant except the netifd ELF,
recovery script, applet and applet backup. It does not update manifests
or swap in unrelated ELFs. The re-compression uses one SDK compressor,
one worker, a fixed epoch and xz 256 KiB blocks. Compression interactions
include layout changes to unrelated files. These are **not** flashable
images or whole-firmware release results.

### Result: an explicit storage cost

The four [SDK executables](data/elf.csv) are stripped static AArch64 ELFs.
The [compressed proxies](data/sizes.csv) differ from one another as follows;
their absolute sizes should **not** be compared with the official download.

| Arm | netifd bytes | SquashFS bytes | SquashFS vs baseline |
|---|---:|---:|---:|
| Baseline `6254af6a` | 1,147,072 | 10,219,940 | 0 |
| New code, wireless off | 1,147,072 | 10,219,020 | −920 |
| Native + fallback | 1,519,904 | 10,367,156 | **+147,216** |
| No applet backup (invalid control) | 1,519,904 | 10,366,316 | +146,376 |
| Native + WAN events (ELF interoperability only) | 1,589,536 | not built | not applicable |

* The enabled ELF costs **372,832 B** (+32.5%) and the proxy **147,216 B**
  (+1.44%) vs baseline, or 148,136 B vs wireless off. The two equal-length
  ELFs are not identical: their sections and hashes differ. GNU size
  reports a BSS increase of 2,224 B with wireless enabled; this does not
  measure resident pages or transient worker memory.
* The original applet backup is 1,864 B raw; the marginal proxy cost of
  retaining it is 840 B here. This does **not** price the complete fallback
  stack. Multiple independent consumers block its removal. The extra WAN
  interpreter adds 69,632 B over the wireless ELF. No second daemon, ELF
  or dynamic library is added for wireless.
* The first pair was staged before the HE correction. After both completed,
  the native build was stopped, its private slot checked against the corrected
  tree, and the sole differing file, feature-gated `wifi/radio.rs`, refreshed
  before the two enabled builds. No changed code was compiled into either
  earlier arm. The published builder takes a single snapshot for all arms.
  The recorded slot was `/tmp/owrt-wireless-recheck`, using a separate
  warm Cargo home to avoid contention. Path-dependent digests can vary.
* APK ownership, integration, recovery archive preparation and both applet
  selectors passed with these ELFs and the installed v0.4.1 metadata.
  The 18 QEMU CLI checks cover usage, deprecated, error and invalid dispatch,
  **not** service startup or device recovery. No complete eleven-component
  image, signature or physical flash validation is implied.
