# AX3000T PPE: decision experiments

Base: owrt-rs 4e099f8d, OpenWrt 25.12.6 981c978e, Linux 6.12.112 with the generic
backport → pending → hack → mediatek series (especially 736-03..05). The
[board audit](../../platform/mt7981b/hardware-engines-and-datapath.md) observed an
empty ppe1, **not** an unreachable second engine. Keep both. The
[December test](../../platform/mt7981b/RESEARCH_LOG_20261208.md) saw IPv6 5T
entries and WED RX acceleration. Do not trade either for a smaller table.

Model before measurement, one MT7981 engine, requested bytes excluding
allocator rounding, debug files and small control objects:

* Hardware: 16,384 × (96 FOE + 16 MIB) = 1,835,008 B. DMA floor unchanged.
* C: 16,384 × (16 accounting + 2 rate-limit) + 4,096 × 8 bucket =
  327,680 B + hash tables + approximately 216 B per flow or bridge child.
* Candidate: 16,384 × (4 owner + 2 rate-limit) + two 4,096 × 4
  keyed indexes = 131,072 B. Budget ~160 B per software flow, ~64 B per
  bridge child, **plus** allocator and sparse index nodes. Predicted fixed
  reduction 192 KiB per engine. Measure the crossover under load. A smaller
  structure does not prove a faster datapath.
* Once bound, steady traffic is forwarded by silicon. A software change
  can affect setup, teardown, miss, stats, queueing or errors; it cannot
  claim higher line rate from instruction counts. Binding pays one FOE
  read, one ordered publication, one read-clear and a cache flush; estimate
  **zero** savings on unavoidable MMIO. Predict four colliding flows should
  all be tracked simultaneously without treating another way as expired.

Experiments by information per minute:

1. (~5 min) Hash/build actual C objects and inventory ABI; replay the same
   resolver, command and register traces with known witnesses. A single
   mismatch outside the explicit decision table blocks promotion.
2. (~10 min) C/Rust synthetic churn, aliases, stale ownership, WED failure,
   sparse debug/TC reads, child expiration, timeout/recovery, A/A then ABBA.
   Initial screening threshold 10%, timing floor ≤3.3%; report noisy or
   smaller effects as unresolved, both gains and losses. No QEMU speed claims.
3. (separate board approval; hours) A/A and matched ABBA windows on stock,
   released control and equal-capacity candidate. Measure occupancy, slab,
   CPU, latency distributions, fallback and sustained usability/navigation
   before accepting any performance conclusion. No device action in CI.
