# Remaining AX3000T validation · not performed or authorised

No firmware was built for installation, transferred, booted or deployed by
this work. These are acceptance criteria for a **separate, approved** lab
exercise. Neither the published field samples in [#26](../ax3000t-field/RESULTS.md)
nor host/QEMU timings are a measurement of this implementation on the router.

## Before any device work

* Qualify a new image and its matching C recovery set on the normal build
  host first. Verify both script owners, the two interpreter lines, netifd
  SHA, exact 15-item stock set, both recovery copies, free space and package
  reinstall/recovery checks. Check sysupgrade metadata, actual SquashFS and
  FIT sizes, rootfs volume headroom, current overlay and preserved files.
  Do not simply replace one callback or boot an old netifd under new scripts.
* Require separate explicit owner approval, an agreed interruption window,
  a spare or isolated router, wired local management, power, a tested
  independent recovery route and backups under the owner's control. Stock
  U-Boot does not automatically roll back. Follow [release](../../RELEASE.md)
  and [AX3000T recovery](../../RUNBOOK_AX3000T_RECOVERY.md). Stop before any
  change if a prerequisite is missing. This document does not authorise a
  field collector, an upgrade, a restart or an outage.

## Required observations

| Question | Paired controls and acceptance evidence |
|---|---|
| Can each client supervise it? | Unchanged C clients first. Confirm production shebang exec, argv, status, waiting, cancellation and reaping. Compare close-in renew, timer replacement, delayed RA and repeated identical events. Check the same-ELF daemon identity probe during overlapping v4 and v6 events, including an orphaned callback; a callback alone must never pass. A Rust protocol-client combination needs its own lane, not simultaneous rollout. |
| Is the network state equivalent? | Use a controlled dual-stack upstream with deterministic snapshots. Compare ordered real ubus calls, ACK/errors, addresses, lifetimes, source-selected routes, delegated and excluded prefixes, resolver state, actual ND sysctl values, availability, steering and firewall reactions. Include off-link v4 routers and both classless options. No public target is needed. |
| Are optional profiles correct? | Only in an authorised lab where supported: 6rd, MAP-E, MAP-T with nat46 present/absent, lw4o6, DS-Lite, 464XLAT, dedicated/inferred zones, absent plugin, stalled lookup, original user hooks, temporary stock marker. Confirm child creation, script-local visibility, non-zero hook exit and no duplicated publication. A captured request alone is not tunnel acceptance. |
| Does it recover? | Compare reconnect, withdrawal, repeated bound, daemon interruption and interrupted callback handling to stock. Verify no second stock transaction after uncertain publication; a later legitimate event still refreshes state. Watch for stuck children, residual routes or stale DNS. Prove paired stock restoration works before approving the new image. |
| What does it cost? | On the same firmware and clients, alternate stock and native windows in balanced order plus A/A noise windows. Keep RA holdoff, Wi-Fi, offload, traffic and event counts fixed; separate empty, ordinary, dense RA and hook-heavy cases. Measure event and steady-state CPU (including descendants), wall p50/p95/p99, wakeups, faults, overlap-aware peak RSS/PSS, idle PSS of netifd, memory pressure, thermal state, uptime and effects on unrelated traffic. Also compare minimal shell in a lab if separately qualified; never install the synthetic test variant from this PR. |

Record event counts, event mix, exposure time and timer settings. Use a
monotonic clock, track missing samples and report uncertainty; publish only
aggregated redacted results. Do not retain client environments, packet data,
addresses, identifiers, private configuration, credentials or firmware in
Git. Stop on lost management, unstable recovery, unexpected service changes,
excessive pressure, or inconclusive controls. A CPU gain cannot buy off
correctness, flash, memory or availability regressions.
