# Kernel module management: pre-implementation comparison

Base: 545fb9bab4b39e5c90b9c37329215b68ca81a27f, PRs 23–34 included.
Release inputs: AX3000T v0.4.1 (kernel 6.12.112), ubox 6f78fa49 and
libubox 7dd12784. No physical hardware, firmware changes or host module
operations. Use disposable files and a test-only kernel recorder. Where
possible, also run the unmodified executables in a diskless, isolated
system guest on its **own** matching OpenWrt kernel and modules.

## Cost model and falsifiable hypotheses

* A cold process pays startup + directory enumeration + metadata + plan
  + optional kernel work. Measure the first four, never convert a recorded
  kernel call into a boot-time saving. Measure a minimal command and
  loaded-list separately to expose process and formatting costs.
* The image has 55 loadable modules, 251 built-in rows, 6 early and
  42 normal configuration entries. The reference looks up and scans
  the same 13,563-byte built-in metadata file per built-in for modprobe,
  modinfo and rmmod. Expect a single indexed pass to save >50% host CPU
  for a PPP probe and a single module query. Test against a root without
  built-ins, too. Early and normal loading don't do this: no such claim.
* A sorted admission plan should avoid whole-catalog traversals on each
  numbered request. Expect smaller changes at boot; selective section
  reads might **regress** relative to the upstream file mappings.
  Count user-space reads and direct allocation requests separately.
* Measure AArch64 stripped ELF, actual APKs and deterministic xz SquashFS
  sizes for the pinned baseline, native with rollback, native without
  legacy ubox payloads and an independent loader ELF alternative. Expect
  the shared variant to save at least 64 KiB compressed versus adding a
  separate static Rust ELF. Expect a net flash cost even without rollback.

## Method and acceptance

Host: optimized Linux release (-Os C and project release Rust), warm-cache
process launches, identical input trees and kernel responses. Preflight
observable status, output, logging, ordered image identities and parameters.
Use alternating ABBA/BAAB, eight rounds, 24 launches per block; also
compare same-binary repeats within blocks. Report per-launch medians,
min/max, paired median CPU delta and median symmetric A/A drift. Treat
changes below max(10%, 3× drift) as unresolved. Retain all samples and
regressions. Time the unmetered programs. Report direct allocation count
and bytes, RSS, PSS and VmHWM on separate instrumented launches. Include
early, full, single-query, PPP probe and loaded-list paths. No claim
about real Cortex-A53 latency, flash lifetime or boot headroom. Require
independent negatives for bad metadata, retries and recovery, not just
matching successes. Validate the actual compressed images including
entry identities, package ownership and independent rollback. Do not
ship the measurement binaries, hooks, VM or fixture configuration.
