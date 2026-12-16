# Receive datapath evidence

Run `packaging/kernel/fe/tests/rx-check.sh` with the pinned Rust compiler.
This drives the candidate's actual poll control flow against an instrumented
adapter (not a kernel or hardware DMA model). It covers ring priority,
budget/exhaustion, descriptor publication after all replacements, allocation
failure, runt/oversize length, GRO delivery vs redirect, counters, and batching.

## Deliberate safety differences from the stock C input

- Establish DMA read ordering after DONE and before sampling metadata; keep the
  store barrier before the CPU doorbell. The streaming page still requires
  explicit DMA sync before CPU/XDP access.
- Do not pass an invalid descriptor length to DMA sync or extend an skb outside
  its allocation. A frame below ETH_HLEN (including after XDP_PASS head/tail
  changes) cannot be sent to eth_type_trans. Count as a receive drop and
  preserve single ownership of the old/replacement buffers.
- Preserve the descriptor's upper DMA address on unchanged slots regardless of
  any earlier successful replacement in the same poll. Stock keeps DMA
  address state across iterations; on 36-bit systems, a skipped slot after
  a successful replacement can reuse the previous slot's upper bits.

## Still hardware-dependent

Measure the full Linux poll incl. GRO, DMA sync, XDP, and software/PPE paths.
Compare CPU per packet, throughput, drop and tail latency across C/Rust with
fixed queue/IRQ affinity and ABBA repeats. Reject any improvement that comes
from lower frame capacity, disabled checksum verification or skipped work.
Current cost model: descriptor fetch/barrier + DMA synchronization and
allocation + protocol delivery/core stack; per-packet C/Rust calls are a
potential added cost. Exact cost on Cortex-A53 has not been measured. A QEMU
symbol/link result does not establish SRAM ordering or cache costs on MT7981.

## Optimization experiment: per-poll view

First isolated QEMU pair (exact MT7981 table, 4 frames/batch, 4,096 frames)
measured 142,585 virtual ticks for C and 186,490 for initial Rust RX:
about 34.81 and 45.53 ticks/frame, respectively. These are QEMU icount
software-work proxies, not wall time, ARM CPU cycles, or line rate.

Model: total RX work = Linux allocator + DMA sync + skb/GRO (shared floor,
not independently measured) + descriptor protocol + Rust/C transitions
(the old Rust path used four additional calls on every packet: ring locator,
acquire/normalize, netdev/reset lookup, commit). Guess these transitions
and the 56-byte per-frame snapshot explain roughly half the 10.72-tick/frame
gap. The next controlled comparison must test this prediction. An unstable
C,C control or <5% total change refutes the practical cost attribution;
then move up to codegen/Linux primitive costs rather than repeat the same
descriptor reshuffling.

The new design projects once per NAPI poll into a bounded ring view; Rust
owns the cursor, descriptor parsing, DMA address preservation, buffer
handoff and publication decisions. Rust reads DONE with a volatile load,
executes the ARM64 equivalent of Linux `__dma_rmb()` (DMB OSHLD with compiler
memory clobber), and publishes only after the Linux write barrier. Kernel
bitmap writes to RESETTING are observed via an aligned relaxed atomic load.
NAPI drains before the backing rings/devices change; the view initializes
only the active ring entries and borrows them during the poll. C keeps the
page pool, sk_buff, XDP/RCU and GRO ABI. The normal pooled path also stops
reading the old DMA address (the page pool derives it from the page).
Raw descriptor layouts and masks are checked against Linux headers.

The new host fixture drives the actual Rust descriptor loads and writes
from aligned RAM words, and checks mailbox publication after rearm,
per-slot 36-bit upper-address preservation, partial delivery/allocation
failure, and no replacement during reset. Together with XDP and generation
source tests this is 5/5. ARM64 no_std compilation and the original Kbuild
C command against exact headers both succeeded. Full-image paired icount
results and hardware effects still need measurement.

## Optimization experiment 2: single-ring specialization

The first projection reduced the Rust proxy from 186,490 to 175,684 ticks
(−5.8% versus initial Rust, still +23.2% versus C 142,585), with functional
direct and payload screens passing. It removed 10,806 ticks out of the
initial 43,905 gap, about one quarter rather than half. Do not treat
Rust/C call count alone as a sufficient explanation.

This phase specializes the same Rust poll algorithm for ordinary 32-bit
NETSYS v2 page_pool with one ring. Selection depends only on immutable
capabilities and geometry, not on workload, budget or XDP presence.
The common loop keeps its cursor in registers until publication, omits
multi-ring/address-width and descriptor-generation branches, and returns
the page-pointer/DMA-address pair in AArch64 argument registers. Generic
RX retains HWLRO ordering, legacy DSA and 36-bit slot semantics. XDP's
Linux layout is prepared only if RCU observes a program, still after
synchronizing the payload; Rust decides the actions and verifies the
pool's mapped length before reserving another buffer.

Hypothesis: lower hot-loop instruction overhead and avoiding unused XDP
preparation recovers another 7–12% versus the 175,684-tick Phase 1 result.
Reject that attribution if the same repeatability-corrected workload
differs by less than 5%; fix a measured dominant cost instead of adding
more specialization. Measure both frame lengths, ordinary and XDP
functional screens, and look at release code footprint. Standalone
warning-denied compilation grew by 584 B Rust and 128 B C before
full link; confirm that the software benefit justifies the code growth.
Host differential model covers 6/6 including single-ring wrap with
redirect flush and deferred cursor publication. No AX3000T measurement.

## Optimization experiment 3: smaller boundary

Phase 2 retest: 157,880 versus Phase 1 175,673 virtual ticks (−10.1%);
C 142,585 (Rust remains +10.7%). The controlled difference is about
3.73 virtual ticks/frame for this workload; do not generalize to
the AX3000T. The next small experiment removes one boundary crossing
per poll by executing the already-selected dirty-mask publication and
the status epilogue in one ABI call, still in DMA barrier / MMIO /
DIM / XDP flush order. RX completion passes a single 8-byte packet
word rather than two register words; the unused original length
is dropped, but hash, checksum, PPE learning and legacy DSA port
are retained. C obtains delivered bytes from the real skb, as before.

Hypothesis: modest proxy gain below the phase 2 specialization, with
no added state or duplicate implementation. Reject any performance
claim inside the measured C,C floor; no extra hot-loop specialization
is justified without further attribution. Standalone ARM64 objects
are −12 B Rust and −20 B C versus phase 2. Host model 7/7 includes
legacy DSA port and NETSYS v3 PPE/checksum bit packing in addition to
all previous ownership tests. Test-only Rust fixture resides under
`tests/`, not the source set staged into firmware.
