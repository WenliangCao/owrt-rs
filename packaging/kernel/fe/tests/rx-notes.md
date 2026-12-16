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
