# TX baseline and acceptance

Baseline: OpenWrt 25.12.6 / Linux 6.12.112 patched Ethernet C source identified by
SHA-256 `4b1923577c0bb3f2c647b931a0bbb0cad4db49d8649e6dd8df5a4531ef47fbfe`.
Run `tests/tx-run.sh /path/to/mtk_eth_soc.c` from the FE package. Without the
argument, it runs the Rust fixture only. With it, it also compares 24,576
deterministic descriptors with original C encoders, covering NETSYS v1/v2/v3,
queue and port selection, checksum, MSS/TSO, VLAN, DSA tagging and the 36-bit
address field. The independent stock compiler baseline is source-level host
evidence, not a physical DMA run.

The transaction owns only unsubmitted slots. The ring's terminal descriptor is
reserved; a slot is validated before requesting a DMA map. Mappings become
visible only behind the Kbuild C adapter's write barrier and doorbell. The same
transaction releases every successful mapping on failure, including when a later
segment fails in the already-reserved tail. RX-origin frames keep page-pool-owned
DMA mappings and only sync for device, and frame ownership lives in the last
descriptor so partial completion cannot recycle head/fragments that hardware
still owns. TX poll uses generic bulk recycling under one RCU read lock; unlike
RX NAPI, it cannot assume locality to the pool. DMA completion ordering and
producer/consumer free-slot ordering use Linux barriers.

Original VLAN adjustment could alter/consume an skb before returning
`NETDEV_TX_BUSY`; candidate does admission first so BUSY preserves the original
skb. These changes affect netdev retries, TX rollback, and XDP multi-buffer
completion. The fake ring checks ownership and error outcomes, and does not
emulate hardware, BPF, Linux SKBs, reset, NAPI scheduling, or cached DMA.

## Cost model and on-board gate

Baseline cost = SKB/fragment DMA setup and cache sync + coherent descriptor
encode + queue bookkeeping/doorbell + completion/recycle + CPU/IRQ scheduling.
Relative contributions are unknown without current same-board perf/counter data.
This implementation uses a single bounded transaction for SKB and XDP, replaces
per-word FFI with volatile writes on explicitly owned descriptor words, and
reuses stock BQL/DIM and queue arbitration. No speed/latency/RAM win is implied
by those choices or by native object size. On an authorized isolated AX3000T,
pair pinned C/Rust TX loads in alternating windows. Compare 64-byte and MTU
frames, bidirectional and parallel streams, XDP multi-buffer and skb fallback,
batch offload enabled and disabled, link flap/reset and DMA failures; collect
CPU/softirq, packet rate, throughput, loss, tail latency, memory and DMA stats
after warmup and a sustained run. Keep both PHY/DSA variants and PPE/WED state
fixed for each pair. A throughput loss, driver drop increase, or lockup under
recovery blocks promotion until independently explained. No hardware run here.

## TCG optimization screen

The initial paired arm64 QEMU `-icount` screen (1,024 measured batches × 4
frames, 128 warmup batches, 64/1500 bytes) found 29.484 C versus 58.109 Rust
ticks/frame for submission, and 23.422 C versus 30.626 Rust for reclaim. Timer
floor was 0.124–0.127 ticks/frame. This ranks proxy costs; it is not native A53
latency, caches, engine throughput, or CPU-utilization evidence.

Working hypothesis: the linear skb was inspected five times and went through
generic partial-map setup even though all map failures for a one-descriptor
packet can occur before any descriptor is written. Separately, old reclaim
resnapshotted the slot in unmap and called the DMA shim unconditionally for
both map entries. A direct, checked one-descriptor QDMA path now inspects the
skb once, reserves and validates the hardware link before map, writes final
ownership once, and uses the same descriptor encoder and Linux DMA/BQL/barrier
primitives. Reclaim reads a typed, C-layout-checked CPU-only slot and calls the
unmap primitive only for actual retained maps. Publication, unmap direction,
the stop gate and both DMA and CPU barriers are unchanged. Expected: substantial
submit gain primarily from fewer calls and spills; smaller reclaim gain because
real Linux unmap, skb return, queue accounting and barriers still dominate.
A paired result flat or worse would reject the dominant-FFI hypothesis and
require instruction attribution before more changes. The ARM64 Rust object
grew from about 5.38 to 6.24 KB of text, mainly from the direct linear path;
verify any hot-path benefit against that storage/ICache tradeoff.

One-boot screens against the unchanged C pair: phase 1 produced 127,935
submit / 107,520 reclaim ticks per 4,096 × 64-B frames, versus 120,769 /
95,939 C. Phase 2 produced 119,234 / 105,408 (1500-B: 119,236 / 105,408).
Phase 2 outlines GSO/scatter-gather, preserves the ARM64 Linux DMA acquire
barrier as inline `dmb oshld` (with compiler memory clobber), validates each
QDMA address at most once in the traversal, and only enters the XDP bulk
read-side section when returning an XDP frame. It did not alter descriptor credit
timing. The C/Rust functional digest remained identical. These screens
check the direction of change; gains below the 5% decision floor are unresolved,
and throughput and latency on an A53 remain unmeasured.

Phase 3A probes remaining reclaim cost without using spare slot words: the
stable NAPI netdev array addresses queues without another accessor call,
the skb length+queue snapshot is a single scalar ABI value, real BQL queue
selection is cached for each consecutive (MAC, queue) run, and the private
poll totals are applied once before DIM sampling. An absent MAC still counts
in the totals, and flushing preserves queue order; per-slot release and DMA
barriers remain unchanged. Unit fixtures check these cases together.

Phase 3A measured 119,746 / 105,281 versus phase 2 at 119,234 / 105,408
(64 B): only +0.43% submit and −0.12% reclaim versus its immediate predecessor.
This rejected cache/counter batching as a worthwhile retained change. Phase 4
disassembly instead targeted repeated descriptor decoding and slot rereads in
the QDMA loop: select PDMA/QDMA once per poll, retain the checked descriptor
address, read slot data/type once, and skip the unmapped secondary field on
QDMA. It leaves C-style BQL/counter ordering and per-slot credits intact. The
submit shim combines Linux lock acquisition with the fields it protects and
returns the producer/completion heads as one compact pair. Rust still decides
admission and does all slot/descriptor transitions. A malformed self-link is
rejected before mapping; other tagged map/rollback checks stay in place.
The eligible standalone ARM64 TX Rust text grew by 644 bytes over phase 2;
retain these changes only if the paired screen justifies the trade.

Phase 4 measured 121,536 / 104,062 versus phase 2 at 119,234 / 105,408
(64 B): +1.93% submit and −1.28% reclaim, worse in total and below the
decision floor in both directions. The extra code and compact entry snapshot
are not retained. The independent self-link rejection is retained as a
correctness guard. Phase 5 tests one final split attributable to the boundary:
a register-returned queue/length pair instead of an out-parameter, and an
adjacent DMA-unmap/SKB-consume adapter call only after Rust has verified one
completed, singly-mapped QDMA skb. It does not defer a descriptor credit or
transfer queue, ownership, or DMA-policy decisions across the boundary.

Phase 5 produced 119,495 / 103,367 ticks (64 B; 1500 B: 119,488 /
103,359). Relative to phase 2: +0.22% submit / −1.94% reclaim, and the
functional guest suite remained identical. Neither change cleared the
decision floor, so the two ABI variants were reverted. Retained: phase 2's
single linear QDMA specialization, checked typed slot ownership, lazy XDP
bulk processing, and the independent self-link guard. Do not market the
proxy as faster TX: phase 2 submit is effectively at parity (−1.27%) and
reclaim remains about 9.9% above C in this screen. Paired physical traffic,
secondary engine/CPU contention and memory pressure remain decisive.
