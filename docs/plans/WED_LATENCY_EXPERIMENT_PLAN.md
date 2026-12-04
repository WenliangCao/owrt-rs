# WED Latency Mitigation Experiment Plan

**Decision context.** No physical router is changed by this PR. This plan is a
staged offline/pre-registered experiment ladder for a later explicitly
authorized measurement window. Rollback remains the existing
`tools/offload_runtime_guard.sh` and `tools/offload_trial_guard.sh` gates.

## Current cost and queue model

The 2026-10-18 HFO+WED measurements showed a LAN TCP p95 regression of roughly
+36–49 ms in the wireless downlink path. The leading model is not CPU saturation
alone; it is queue formation behind Wireless Ethernet Dispatch:

```text
queueing delay ≈ queued MPDUs × serialization+aggregation time
```

In exact upstream `mt7915/mcu.c:2358-2359` at OpenWrt 25.12.6 mt76 r3, RED token
watermarks are hardcoded to:

```text
high = 4096 - 256        = 3840 MPDUs
low  = 3840 - 1536       = 2304 MPDUs
```

At approximately 500 Mbps Wi-Fi throughput, 2304–3840 queued MPDUs corresponds
to roughly **55–92 ms** of hardware queue backlog using the measured packet-size
mix. This is compatible with the observed +36–49 ms p95 jump, but remains a
hypothesis until loaded token-occupancy telemetry proves queuing in the WA token
pool rather than PLE per-STA queues or client uplink. The model predicts lower
effective RED watermarks reduce latency but can reduce throughput if set too
low; mice/elephant admission and WMM priority reduce control/mice queueing
behind elephants without dropping aggregate throughput.

Every stage records enough telemetry to reject this model: WED token state,
per-AC hardware queue depth, CPU per GiB, throughput, LAN TCP latency, RPM,
unmarked BE interactive latency, and PPE bind counter growth.

## Pre-experiment instrument requirements

1. Minimum effects of interest: 2 ms p95 latency change, 5% throughput change,
   and 15% CPU/GiB change relative to the SFO baseline. The stricter 70%
   CPU/GiB reduction remains the Stage 3 adoption threshold, not the measurement
   MEI.
2. Repeat baseline twice before candidate measurements. If baseline spread is
   more than one third of those thresholds, fix the measurement window before
   evaluating candidates.
3. Offload proof uses packet/byte growth in `ppe0/bind` and `ppe1/bind` for both
   directions of the selected flow tuple. Conntrack `HW_OFFLOAD` flags alone are
   not evidence of hardware forwarding.
4. Record `/proc/stat` before/after, `wed_red_watermark`, WED `txinfo`,
   `mt7915/hw-queues`, PPE bind entries, WED resets, and kernel OOM evidence.
5. Primary user-experience metrics are macOS `networkQuality -v` RPM and
   concurrent unmarked BE interactive latency (fixed page load or unmarked
   UDP/ICMP RTT), measured in both single-client and multi-client ("1 bulk
   download + 1 interactive client") scenarios.

## Stage 0 — zero-code 25.12.6 re-baseline

Candidates:

- stock 25.12.6, hardware flow offload disabled;
- stock 25.12.6, HFO+WED enabled;
- `packet_steering=1`;
- `packet_steering=2`.

Purpose: re-establish the exact baseline on the target image, measure instrument
noise, measure loaded `txinfo` `TX_BM` used-token occupancy against
`rate × added_delay`, and decide whether packet steering is a zero-code CPU
mitigation or a confounder. Stage 2 is entered only if token-pool backlog is
confirmed. Prediction: packet steering changes CPU distribution but does not
remove the 55–92 ms WED token queue.

Stop/move-on rule: if stock HFO+WED no longer reproduces at least +20 ms LAN TCP
p95 versus software offload, stop and re-open the cost model before testing any
mitigation.

## Stage 1 — zero-kernel fw4 admission and WMM priority

Use `/etc/owrt-fw4-offload.conf`; stock firewall output remains unchanged when
the file is absent. First check and record `net.netfilter.nf_conntrack_acct=1`;
without it `ct bytes` rules are forbidden.

Candidates:

1. admission threshold only: `ct bytes > N` elephants offload, mice stay in the
   slower but lower-queue path (`N` sweep: 64 KiB, 256 KiB, 1 MiB);
2. excluded control/mice ports only, initially DNS port 53;
3. WMM/EDCA priority only: `mice_wmm=vi` (`meta priority 0:105`, UP 5) or
   `mice_wmm=vo` (`0:106`, UP 6), with `wmm_max_bytes` defaulting to 16 KiB so
   elephant slow-start bursts are never promoted;
4. combined mice admission + WMM;
5. local control-plane priority: `local_syn_wmm=vo` (cannot use LAN TCP
   handshake p95 as its pass gate because it boosts that handshake itself).

Purpose: measure whether preventing elephant admission and/or preempting at
EDCA reduces user-visible latency without throughput collapse. Measure macOS
`networkQuality -v` RPM and concurrent unmarked BE interactive latency in both
single-client and multi-client scenarios. Prediction: DNS/control and short TCP
improve first; bulk throughput should remain within 5%.

## Stage 2 — mt7915 WED RED live watermark sweep

Using the kernel patch in `packaging/kernel/mt76`, sweep:

```text
2048/1024 -> 1024/512 -> 512/256 -> 256/128
```

Always rollback with:

```sh
echo default > /sys/kernel/debug/ieee80211/phy0/mt76/wed_red_watermark
# or exact compile-time stock regardless of module parameters:
echo stock > /sys/kernel/debug/ieee80211/phy0/mt76/wed_red_watermark
```

Prediction: queue latency falls approximately monotonically, while throughput is
flat until the watermark becomes too small to sustain aggregation. The first
setting violating throughput or causing WED instability terminates the sweep;
do not average over a reset window.

Build artifacts use `tools/build_mt76_wed_kmod.sh`; compare `.ko` SHA256,
`vermagic`, and `depends` against the pinned stock OpenWrt 25.12.6
`kmod-mt7915e`, then compare `modinfo /lib/modules/$(uname -r)/mt7915e.ko` on
the router against the candidate before loading it. Both `vermagic` and
`depends` must match exactly; `tools/mt7915_kmod_trial_guard.sh` enforces this
again immediately before arming.

Stage 2 uses the zero-overlay guard workflow: the candidate exists only as
`/tmp/owrt-mt7915-trial-$TOKEN/mt7915e.ko` with `mt7915e.sha256`; the guard
loads it with tmpfs-only `insmod`, keeps a detached rollback timer independent
of Wi-Fi/SSH, rolls back through stock `modprobe mt7915e` from the untouched
ROM/overlay, and forces `/sbin/reboot -f` if that restore path fails. The first
trial must verify whether WED permits live `rmmod` detach after `wifi down`; if
not, live reload is unsupported and any further experiment requires a separate
explicitly authorized one-shot reboot-fused trial. Persistence after a winning
configuration is a separate post-gate decision.

`apk add --force-reinstall kmod-mt7915e` remains only the post-adoption package
rollback after a winning configuration has deliberately been persisted.

## Stage 3 — combined Pareto selection

Combine only winners that passed their independent gates. Evaluate the Pareto
frontier over throughput, CPU/GiB, RPM, and unmarked BE interactive latency.
A candidate is adopted only if all SFO-baseline gates pass:

- same-throughput CPU/GiB reduction >= 70%;
- throughput drop <= 5%;
- RPM drop <= 5%;
- unmarked BE interactive p95 <= baseline + max(2 ms, 10%);
- zero WED resets/SER and zero OOMs;
- bidirectional PPE BIND packet/byte growth when hardware offload is expected.

Stop criteria:

- a configuration passes every gate and no remaining configuration is predicted
  to improve p95 by more than instrument noise; or
- all watermark reductions cost >5% throughput and Stage 1 gains are below the
  pre-registered adopt threshold; in that case report the negative result and do
  not continue tuning by intuition.

`wed->wlan.nbuf` is a future follow-up candidate only if Stage 0 confirms WA
token queuing and Stage 2 fails to move the needle. It affects `token_start` and
DMA ring allocation, requires reboot, and is not part of this PR.

## Rollback and evidence hygiene

Every window starts from a known-good ruleset and stock watermark. Existing
`tools/offload_runtime_guard.sh` and `tools/offload_trial_guard.sh` remain the
outer rollback gates. Raw command output is captured before analysis; failed or
aborted windows are retained and never selectively rerun. Analyze results with:

```sh
owrt-tools wed-profile analyze runs.json --output verdict.json
```
