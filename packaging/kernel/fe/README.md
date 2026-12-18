# MT7981 Frame Engine (opt-in)

The default remains the upstream C driver. [Build the paired kernels and
packages](openwrt/README.md) in disposable OpenWrt trees; [read the
measurements and remaining gates](../../../docs/reviews/fe/README.md)
before interpreting the results. This is not a release selector.

## What changes

The Rust selection removes `mtk_eth_soc.o` from the linked MediaTek
driver. It is not a second platform driver or a wrapper calling the old
entry points. [Kbuild](fe.mk) links one freestanding, soft-float ARM64
object with the Linux-facing C adapters. [Staging](stage.sh) imports
the immutable register maps, clock strings and SoC/device tables from
the hash-locked source, not its functions. MT7981B is the qualification
target. Retaining other SoC tables does not establish support on those
devices.

- [Probe](src/probe.rs) tracks publication separately from allocation.
  [Control](src/control.rs) uses the successful-open port set to decide
  which transitions own shared DMA. [Hardware](src/hw.rs) owns clocks,
  NETSYS programming and recovery.
- [DMA](src/dma.rs) prepares and publishes rings.
  [RX](src/rx.rs) obtains a mapped replacement before retiring a buffer.
  [TX](src/tx.rs) uses a direct single-buffer fast path and a
  transaction for multi-descriptor mappings; both use the same completion
  path for reclamation.
  [Interrupts](src/irq.rs) rearm a running direction only after NAPI
  hands it back.
- [Link](src/link.rs) and [statistics](src/stats.rs) implement MAC and
  PHY control, counters, EEE and hardware LRO. Linux retains its data
  structures, APIs, synchronization primitives and callback ABI. C here
  also owns layout-sensitive field access, callback tables, macros,
  devres integration and other kernel-specific operations. This is **not**
  a zero-C implementation.
- PPE still owns the flow algorithm. The [allocation boundary](table.h)
  covers only the selected provider's device-managed tables. Stock WED
  gets FE-specific consumer lifetime handling in separately selected
  translation units. A separately staged Rust WED owns its own handshake.
  Joint Linux staging order is WED, PPE, then FE. The default paired
  OpenWrt recipe keeps the C PPE/WED algorithms. An explicit [combined
  source build](openwrt/README.md#full-configuration-with-selectable-rust-ppe-and-wed)
  can select either or both pinned providers in both arms.

These are design boundaries, not proofs of physical DMA ordering. A
linked object, boot in an emulated guest, and a complete board test
answer different questions. Do not mix the C and Rust kernel packages
or use the public kmod feed as a substitute for matching builds.
