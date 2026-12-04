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
mix. This directly matches the observed +36–49 ms p95 jump. The model predicts:
lower effective RED watermarks reduce latency but can reduce throughput if set
too low; mice/elephant admission and WMM priority reduce control/mice queueing
behind elephants without dropping aggregate throughput.

Every stage records enough telemetry to reject this model: WED token state,
per-AC hardware queue depth, CPU per GiB, throughput, LAN TCP latency, and PPE
bind counter growth.

## Pre-experiment instrument requirements

1. Minimum effects of interest: 2 ms p95 latency change, 5% throughput change,
   and 15% CPU/GiB change.
2. Repeat baseline twice before candidate measurements. If baseline spread is
   more than one third of those thresholds, fix the measurement window before
   evaluating candidates.
3. Offload proof uses packet/byte growth in `ppe0/bind` and `ppe1/bind` for both
   directions of the selected flow tuple. Conntrack `HW_OFFLOAD` flags alone are
   not evidence of hardware forwarding.
4. Record `/proc/stat` before/after, `wed_red_watermark`, WED `txinfo`,
   `mt7915/hw-queues`, PPE bind entries, WED resets, and kernel OOM evidence.

## Stage 0 — zero-code 25.12.6 re-baseline

Candidates:

- stock 25.12.6, hardware flow offload disabled;
- stock 25.12.6, HFO+WED enabled;
- `packet_steering=1`;
- `packet_steering=2`.

Purpose: re-establish the exact baseline on the target image, measure instrument
noise, and decide whether packet steering is a zero-code CPU mitigation or a
confounder. Prediction: packet steering changes CPU distribution but does not
remove the 55–92 ms WED token queue.

Stop/move-on rule: if stock HFO+WED no longer reproduces at least +20 ms LAN TCP
p95 versus software offload, stop and re-open the cost model before testing any
mitigation.

## Stage 1 — zero-kernel fw4 admission and WMM priority

Use `/etc/owrt-fw4-offload.conf`; stock firewall output remains unchanged when
the file is absent.

Candidates:

1. admission threshold only: `ct bytes > N` elephants offload, mice stay in the
   slower but lower-queue path (`N` sweep: 64 KiB, 256 KiB, 1 MiB);
2. excluded control/mice ports only, initially DNS port 53;
3. WMM/EDCA priority only: `mice_wmm=vi` (`meta priority 0:105`, UP 5) or
   `mice_wmm=vo` (`0:106`, UP 6);
4. combined mice admission + WMM;
5. local control-plane priority: `local_syn_wmm=vo`.

Purpose: measure whether preventing elephant admission and/or preempting at
EDCA reduces p95 without throughput collapse. Prediction: DNS/control and short
TCP improve first; bulk throughput should remain within 5%.

## Stage 2 — mt7915 WED RED live watermark sweep

Using the kernel patch in `packaging/kernel/mt76`, sweep:

```text
2048/1024 -> 1024/512 -> 512/256 -> 256/128
```

Always rollback with:

```sh
echo default > /sys/kernel/debug/ieee80211/phy0/mt76/wed_red_watermark
```

Prediction: queue latency falls approximately monotonically, while throughput is
flat until the watermark becomes too small to sustain aggregation. The first
setting violating throughput or causing WED instability terminates the sweep;
do not average over a reset window.

## Stage 3 — combined Pareto selection

Combine only winners that passed their independent gates. Evaluate the Pareto
frontier over throughput, CPU/GiB, and LAN TCP p95. A candidate is adopted only
if all gates pass:

- same-throughput CPU/GiB reduction >= 15%;
- throughput drop <= 5%;
- LAN TCP p95 <= baseline + max(2 ms, 10%);
- zero WED resets and zero OOMs;
- bidirectional PPE BIND packet/byte growth when hardware offload is expected.

Stop criteria:

- a configuration passes every gate and no remaining configuration is predicted
  to improve p95 by more than instrument noise; or
- all watermark reductions cost >5% throughput and Stage 1 gains are below the
  pre-registered adopt threshold; in that case report the negative result and do
  not continue tuning by intuition.

## Rollback and evidence hygiene

Every window starts from a known-good ruleset and stock watermark. Existing
`tools/offload_runtime_guard.sh` and `tools/offload_trial_guard.sh` remain the
outer rollback gates. Raw command output is captured before analysis; failed or
aborted windows are retained and never selectively rerun. Analyze results with:

```sh
owrt-tools wed-profile analyze runs.json --output verdict.json
```
