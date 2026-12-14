# Wireless: pre-measurement contract

Common baseline: 6254af6a83417186080ee5703ff1077645548ad6 (main after
#31), stock and v0.4.1 AX3000T 25.12.6 files. Keep the same data, linker,
profile, toolchain and flags for comparisons; neither WAN callbacks nor
unrelated new components are enabled. All device effects are replaced
**only in tests**; no hardware commands on the build host.

Cost per activation = netifd projection + ucode/CLI startup + handler CPU
+ kernel/wpad service and association time. For one automatic-address AP
on an existing radio, expect one handler exec, one MAC helper, at least
three iw commands (antenna, distance, power), four to five self calls
(set data, set vif, status, process registrations and up) beyond necessary
wpad calls. Initial antenna changes add two wpad resets and wdev cleanup;
these are not free to remove. A no-change reload already runs **zero**
handlers. Getting a stable radio should dominate any CPU savings on real
hardware: do not infer time-to-beacon or system-wide power from code size,
syscall counts, host time, or qemu. Expect higher static ELF size, a
short-lived worker, no extra resident daemon and no unqualified package
removals.

1. Verify complete ordered output, helper/IPC inputs and side files with
   the published interpreter and scripts, replacing only I/O, board and
   kernel boundaries with deterministic fixtures. Measure the floor of a
   process + fixture. Include negative controls. Priority: correctness and
   identifying hidden contracts. Estimate: tens of minutes.
2. Measure release-mode host CPU and allocations for identical projection
   inputs, timing unchanged controls and changed implementation in
   interleaved rounds. Keep independent AArch64 qemu checks for semantics,
   not native CPU or RSS. Report raw samples, medians, resolution, traffic
   counts and test-only instrumentation overhead. Aim to detect differences
   above 10% and 3x same-implementation noise. Estimate: minutes.
3. Build baseline / opt-in plus fallback / eligible Rust-only candidate.
   Report ELF and same-compressor SquashFS deltas separately; inventory
   consumers before considering removal. No extrapolation from standalone
   compressed files to firmware. Estimate: minutes. A missing build is a
   blocker, never a zero. Hardware protocol and recovery gates separate.

## Follow-up measurement (registered after projection, before measuring render)

Projection alone cannot justify a handler cost claim. Compare the pinned
ucode source at -Os (x86-64, host json-c and libmd) with a diagnostic
release netifd binary on the same host. Use one fresh process per arm,
identical I/O stubs as the interpreter checks and process floors. Require
the host interpreter to reproduce **every** captured interpreter trace
before timing. Include candidate profile file verification, split dump
input, schema conversion, planning and a worker spawn (no real I/O);
validate the resulting files and wpad arguments on every sampled run.
Use 8 ABBA groups per case: empty invocation floor, one AP, three APs,
AP plus station, credential sidecars and unchanged prior antenna record.
Capture child CPU, wall, VmHWM and rollup RSS/PSS and keep all observations.
Same 10% and 3x same-code noise criterion applies to CPU per case, no
subtraction, no aggregation into an overall score. Compare memory in the
diagnostic process only. Neither arm measures on-router resident overhead,
real system calls to wpad or effects of scheduling. Do not equate time
under emulation to Filogic time.

### Replication after the first handler trial

The fresh-process floor proved noisy (same-arm CPU differences of
32% and 61%). Keep that run and repeat on the final source, with the
same workloads and criteria, averaging eight consecutive fresh processes
per observation before comparing same-arm pairs. Keep all individual
measurements. This is a separate sensitivity check: 6 workloads × 8 ABBA
groups × 4 observations × 8 invocations. Do not mix the two experiments.

### Review correction sensitivity

The first replication preceded a VHT role/subordinate-field correction.
Keep both recorded trials. Repeat only the batch-of-eight plan, unchanged,
on the revised source. The added 64 explicitly toggled capability cases
are correctness probes, **not** replacement workload samples. Record a
third standalone file; do not pool across revisions, cherry-pick trials,
repeat to significance or transfer a previously detected reduction to
a newer binary. Accept a direction for the corrected render arm only
when that arm independently clears its own gate. The projection kernel
is unchanged by this correction.

### Explicit HE fields after single-option testing

The independent survey of schema options found a second issue affecting
the measured HE rendering path: fallback widths and centers overwrote
user-specified values. Retain the third trial and add one separate final
sensitivity run of exactly the same six workloads and eight-process plan
on the production code at 735a3772. Record this as handler-he.csv. The
additional option cases are correctness checks only. Keep the existing
CPU noise gate even if it leaves all differences unresolved. No pooling,
selective reruns or transfer across binaries.
