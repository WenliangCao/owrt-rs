# MT7981 software-path falsification benchmark

This is **not** a hardware speed claim. A guest invokes production QDMA TX, NAPI
completion, and RX poll on the **exact MT7981 SoC table**. The Linux allocator,
DMA API, page_pool, skb, BQL, and GRO are real; interrupt delivery, descriptor
completion, SRAM, and MMIO are not. No network interface or real hardware
is exercised. A faster QEMU counter can coexist with slower AX3000T forwarding.

## Install / run

Stage both ordinary direct fixtures. In both disposable source trees also copy
this directory's `direct-bench.h` to `drivers/net/ethernet/mediatek/fe_direct_bench.h`,
refresh `direct-payload.c` as `fe_direct_payload.c`, and enable `-DFE_SOFTBENCH`
for that translation unit. Production builds omit all test objects and macros.
Without the boot parameter `fe_softbench=1`, the ordinary payload test is
unchanged and the benchmark does not run. Set this parameter with:

```sh
qemu-system-aarch64 -machine virt -cpu cortex-a53 -smp 1 -m 768M \
  -icount shift=0,sleep=off,align=off -display none -serial stdio \
  -monitor none -net none -no-reboot -kernel IMAGE \
  -append 'console=ttyAMA0 rdinit=/no-such-init panic=1 fe_softbench=1'
```

Use the same QEMU version, machine/security flags, RAM, CPU, guest config,
kernel patches, CPU count and instrumentation for both arms. Build and
capture C,C as the noise floor, Rust,Rust as candidate repeatability, then
C,Rust,Rust,C. Compare only logs containing an ordinary payload success
and `fe-softbench: status=0`. Both 64 and 1500-byte rows must report 4096 RX
and TX frames and an equal digest per size. Sizes include Ethernet header,
not preamble, FCS or interframe gap.

## Cost model and counter-evidence

- RX measured: descriptor observations, software ordering, CPU DMA sync, page
  pool replacement, skb construction and GRO enqueue; excluded reinjection,
  frame fill, GRO list drain, digest, and freeing the delivered skb.
- TX submit measured: actual descriptor programming, ownership bookkeeping,
  DMA mapping, BQL, queue gates and RAM-backed doorbell; excluded SKB
  allocation/data fill and fake DMA completion writes.
- TX reclaim measured: actual QDMA descriptor traversal, validation,
  DMA unmapping, freeing skb, BQL, DIM and RAM-backed release doorbell.
- Hypothesis to challenge: added FFI and ordering checks can outweigh Rust's
  simpler ownership flow on small packets. Clear contrary evidence is a
  consistent direction above the measured repeatability floor in all
  same-size paired observations. Without that floor, report unresolved.
- Initial signal bar: ~5% **software** cost change. Verify two repeated
  observations are within one-third of the bar before interpreting size or
  direction; revise this only using measured floor and recorded rationale.
- The guest architectural timer's raw ticks are QEMU virtual time under
  deterministic icount, not physical elapsed time or CPU cycles. Report
  `ticks/frame`; don't turn it into line-rate throughput, wall-clock time or
  Cortex-A53 latency. The two-timestamp empty calibration is shown separately
  (do not blindly subtract it as a causal decomposition).
- RX min/max are per timed batch, not packet-latency percentiles. Wall
  timestamps cannot be compared to these counters. AMBA, PCIe/WDMA/GMAC,
  Linux real cache misses, NAPI IRQs and dual-core interaction are outside
  the test. Always report the before/after feature and test matrix as well
  as any faster counter.

For measured evidence on AX3000T, keep exact build IDs and compare physical
C/Rust same-board ABBA with directional packet generator, minimum and MTU
frames, mixed/WED/PPE/device IRQ paths, fixed I/O endpoints and affinity,
samples for idle, saturated, and p99 latency plus CPU/drop telemetry.
