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
