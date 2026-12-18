// SPDX-License-Identifier: GPL-2.0-only
//! PDMA receive ownership. The completed slot owns one buffer until a fully
//! allocated/mapped replacement exists. After that the retired buffer belongs
//! to exactly one of the stack, page pool, XDP TX, redirect, or the allocator.

use crate::Ptr;
use core::{
    mem::MaybeUninit,
    ptr,
    sync::atomic::{AtomicUsize, Ordering},
};

// The opaque suffix (notably xdp_rxq_info) remains wholly kernel-owned.
// Neither this prefix nor padding is ever read wholesale. Only addresses
// returned by the ABI shim are used; Linux chooses its own ring stride.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Prefix {
    desc: *mut u32,
    data: *mut Ptr,
    _physical: u64,
    frag_size: u16,
    buf_size: u16,
    dma_size: u16,
    _state: u16,
    cursor: u16,
    _reserved: [u16; 3],
    pool: Ptr,
}

const _: () = {
    assert!(core::mem::offset_of!(Prefix, frag_size) == 24);
    assert!(core::mem::offset_of!(Prefix, cursor) == 32);
    assert!(core::mem::offset_of!(Prefix, pool) == 40);
};

#[derive(Clone, Copy)]
struct Ring {
    ring: Ptr,
    desc: *mut u32,
    data: *mut Ptr,
    pool: Ptr,
    cursor: *mut u16,
    mask: u32,
    capacity: u32,
    frag_size: u32,
    arm: u32,
}

#[repr(C)]
struct Config {
    state: *mut usize,
    dev: [Ptr; 3],
    rings: u32,
    schema: u32,
    stride_words: u32,
    length_mask: u32,
    length_shift: u32,
    csum_mask: u32,
    addr_mask: u32,
    pool_limit: u32,
    ring: [*mut Prefix; 4],
}

impl Config {
    #[inline]
    unsafe fn view(&self, index: usize) -> Ring {
        // SAFETY: each index below rings names an initialized RX queue
        // until the NAPI owner exits. Only it can change the cursor.
        unsafe {
            let p = *self.ring.get_unchecked(index);
            let capacity = (*p).buf_size as u32;
            Ring {
                ring: p.cast(),
                desc: (*p).desc,
                data: (*p).data,
                pool: (*p).pool,
                cursor: &raw mut (*p).cursor,
                mask: u32::from((*p).dma_size).wrapping_sub(1),
                capacity,
                frag_size: (*p).frag_size as u32,
                arm: if self.schema == 0 {
                    1 << 30
                } else {
                    (capacity & self.length_mask) << self.length_shift
                },
            }
        }
    }
}

#[repr(C)]
struct Packet {
    foe: u32,
    flags: u32,
}

#[repr(C)]
struct RxFast {
    dma: *mut u32,
    data: *mut Ptr,
    ring: *mut Prefix,
    dev: [Ptr; 3],
    state: *mut usize,
    length_mask: u32,
    csum_mask: u32,
    cap: u32,
    arm: u32,
    mask: u16,
    calc: u16,
    desc_shift: u16,
    length_shift: u16,
}

#[derive(Clone, Copy)]
#[repr(C)]
union RxSlot {
    meta: u64,
    dma: u64,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct RxItem {
    data: Ptr,
    slot: RxSlot,
}

const _: () = {
    assert!(core::mem::size_of::<RxFast>() == 80);
    assert!(core::mem::size_of::<RxItem>() == 16);
};

#[derive(Default)]
#[repr(C)]
struct Buffer {
    data: Ptr,
    dma: u64,
}

const RX_BATCH: usize = 16;

unsafe extern "C" {
    fn fe_os_rx_begin(eth: Ptr, fast: *mut RxFast) -> bool;
    fn fe_os_rx_config(eth: Ptr, out: *mut Config);
    fn fe_os_rx_frag_alloc(size: u32) -> Ptr;
    fn fe_os_rx_map(eth: Ptr, data: Ptr, len: u32, dma: &mut u64) -> bool;
    fn fe_os_rx_unmap(eth: Ptr, dma: u64, len: u32);
    fn fe_os_rx_frag_free(data: Ptr);
    fn fe_os_rx_drop(dev: Ptr);
    fn fe_os_rx_pool_batch(
        napi: Ptr,
        eth: Ptr,
        ring: Ptr,
        items: *mut RxItem,
        count: u32,
        redirect: &mut bool,
    ) -> u32;
    fn fe_os_rx_skb(data: Ptr, size: u32, len: u32) -> Ptr;
    fn fe_os_rx_deliver(napi: Ptr, eth: Ptr, skb: Ptr, dev: Ptr, mac: u32, packet: Packet) -> u32;
    fn fe_os_rx_complete(eth: Ptr, dirty: u32, done: u32, bytes: u32, redirect: bool);
    fn fe_os_rx_redirect(dev: Ptr, xdp: Ptr, prog: Ptr) -> i32;
    fn fe_os_rx_frame(xdp: Ptr) -> Ptr;
    fn mtk_xdp_submit_frame(eth: Ptr, frame: Ptr, dev: Ptr, dma_map: bool) -> i32;
    fn fe_os_rx_bad_action(dev: Ptr, prog: Ptr, act: u32);
    fn fe_os_rx_exception(dev: Ptr, prog: Ptr, act: u32);
}

const DONE: u32 = 1 << 31;
const SPECIAL: u32 = 1 << 22;
const VLAN: u32 = 1 << 15;
const RESETTING: usize = 1 << 1;
const HAS_FOE: u32 = 1;
const CSUM: u32 = 2;
const LEARN: u32 = 4;
const DSA_VLAN: u32 = 8;

const ABORTED: u32 = 0;
const DROP: u32 = 1;
const PASS: u32 = 2;
const TX: u32 = 3;
const REDIRECT: u32 = 4;
const TX_ERROR: u32 = 5;

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn fe_rx_xdp_action(
    eth: Ptr,
    dev: Ptr,
    xdp: Ptr,
    prog: Ptr,
    act: u32,
) -> u32 {
    // SAFETY: Linux holds RCU for prog, has initialized xdp from a synced page,
    // and leaves this caller responsible for recycling action failures.
    unsafe {
        match act {
            PASS | DROP => act,
            REDIRECT => {
                if fe_os_rx_redirect(dev, xdp, prog) == 0 {
                    REDIRECT
                } else {
                    DROP
                }
            }
            TX => {
                let frame = fe_os_rx_frame(xdp);
                if frame.is_null() || mtk_xdp_submit_frame(eth, frame, dev, false) != 0 {
                    TX_ERROR
                } else {
                    TX
                }
            }
            _ => {
                if act != ABORTED {
                    fe_os_rx_bad_action(dev, prog, act);
                }
                fe_os_rx_exception(dev, prog, act);
                DROP
            }
        }
    }
}

fn mac_index(schema: u32, word: u32) -> u32 {
    if schema == 3 {
        match (word >> 26) & 15 {
            2 => 1,
            15 => 2,
            _ => 0,
        }
    } else if schema == 0 || word & SPECIAL != 0 {
        0
    } else {
        ((word >> 19) & 7).wrapping_sub(1)
    }
}

/// NETSYS descriptor ownership uses Linux dma_rmb() (ARM64 dmb oshld).
/// Keep the compiler memory clobber: descriptor words and array reads
/// must follow the DONE observation as well as being ordered on the bus.
#[inline(always)]
fn dma_read_barrier() {
    #[cfg(target_arch = "aarch64")]
    // SAFETY: barrier does not access memory or alter the stack/flags.
    unsafe {
        core::arch::asm!("dmb oshld", options(nostack, preserves_flags))
    }
    #[cfg(all(not(target_arch = "aarch64"), test))]
    core::sync::atomic::compiler_fence(Ordering::Acquire);
}

/// Reserve replacement for streaming (non-page-pool) rings before consuming
/// the completed buffer. A null result leaves the original descriptor intact.
unsafe fn replacement_streaming(eth: Ptr, ring: &Ring) -> Option<Buffer> {
    let mut buffer = Buffer::default();
    // SAFETY: NAPI owns the ring; the snapshot binds geometry.
    unsafe {
        buffer.data = fe_os_rx_frag_alloc(ring.frag_size);
        if buffer.data.is_null() {
            return None;
        }
        if !fe_os_rx_map(eth, buffer.data, ring.capacity, &mut buffer.dma) {
            fe_os_rx_frag_free(buffer.data);
            return None;
        }
    }
    Some(buffer)
}

#[inline(always)]
fn pack_meta(foe: u32, flags: u32, length: u32, mac: u32) -> u64 {
    (foe as u64) | ((flags as u64) << 16) | ((length as u64) << 32) | ((mac as u64) << 48)
}

#[inline(always)]
unsafe fn commit_rx_batch(
    napi: Ptr,
    eth: Ptr,
    f: &RxFast,
    items: *mut RxItem,
    batch_start: u32,
    count: usize,
    redirects: &mut bool,
) -> u32 {
    unsafe {
        let bytes = fe_os_rx_pool_batch(napi, eth, f.ring.cast(), items, count as u32, redirects);
        let desc_base = f.dma.cast::<u8>();
        let data_arr = f.data;
        let mask = u32::from(f.mask);
        let desc_shift = u32::from(f.desc_shift);
        let arm = f.arm;
        for j in 0..count {
            let idx = ((batch_start + j as u32) & mask) as usize;
            let desc = desc_base.wrapping_add(idx << desc_shift).cast::<u32>();
            let item = &*items.add(j);
            if !item.data.is_null() {
                *data_arr.add(idx) = item.data;
                desc.write_volatile(item.slot.dma as u32);
            }
            desc.add(1).write_volatile(arm);
        }
        bytes
    }
}

/// Fast path for a single 32-bit NETSYS v2 page-pool ring (e.g. MT7981).
/// Harvests up to RX_BATCH ready descriptors under a single dma_rmb(),
/// delivers them in one batched C pass, and re-arms descriptors in order.
#[inline(always)]
unsafe fn receive_fast(napi: Ptr, budget: i32, eth: Ptr, f: &RxFast) -> i32 {
    let mut done = 0i32;
    let mut bytes = 0u32;
    let mut redirects = false;
    // SAFETY: caller provides live ring, C state, and unique cursor access.
    unsafe {
        let state = AtomicUsize::from_ptr(f.state);
        let desc_base = f.dma.cast::<u8>();
        let data_arr = f.data;
        let mask = u32::from(f.mask);
        let desc_shift = u32::from(f.desc_shift);
        let len_shift = u32::from(f.length_shift);
        let len_mask = f.length_mask;
        let csum_mask = f.csum_mask;
        let cap_len = f.cap;
        let arm = f.arm;
        let mut cursor = u32::from(f.calc);
        let mut items = [MaybeUninit::<RxItem>::uninit(); RX_BATCH];

        while done < budget {
            let cap = ((budget - done) as usize).min(RX_BATCH);
            let start = (cursor + 1) & mask;
            let mut scanned = 0usize;
            while scanned < cap {
                let idx = ((start + scanned as u32) & mask) as usize;
                let desc = desc_base.wrapping_add(idx << desc_shift).cast::<u32>();
                if desc.add(1).read_volatile() & DONE == 0 {
                    break;
                }
                scanned += 1;
            }
            if scanned == 0 {
                break;
            }
            // One acquire-load barrier orders all scanned DONE observations
            // before any rxd4 or payload buffer reads in this batch.
            dma_read_barrier();

            let mut batch_start = start;
            let mut n_valid = 0usize;
            for i in 0..scanned {
                let idx_u32 = (start + i as u32) & mask;
                let idx = idx_u32 as usize;
                let desc = desc_base.wrapping_add(idx << desc_shift).cast::<u32>();
                let ctrl = desc.add(1).read_volatile();
                let word = desc.add(3).read_volatile();
                let mac = if word & SPECIAL != 0 {
                    0
                } else {
                    ((word >> 19) & 7).wrapping_sub(1)
                };
                let mut handled = false;
                if mac < f.dev.len() as u32 {
                    let dev = *f.dev.get_unchecked(mac as usize);
                    if !dev.is_null() && state.load(Ordering::Relaxed) & RESETTING == 0 {
                        let length = (ctrl >> len_shift) & len_mask;
                        if length <= cap_len && length >= 14 {
                            let foe = word & 0x3fff;
                            let flags = (u32::from(foe != 0x3fff) * HAS_FOE)
                                | (u32::from(word & csum_mask != 0) * CSUM)
                                | (u32::from((word >> 14) & 0x1f == 0xf) * LEARN);
                            items.get_unchecked_mut(n_valid).write(RxItem {
                                data: *data_arr.add(idx),
                                slot: RxSlot {
                                    meta: pack_meta(foe, flags, length, mac),
                                },
                            });
                            n_valid += 1;
                            handled = true;
                        } else {
                            if n_valid != 0 {
                                bytes = bytes.wrapping_add(commit_rx_batch(
                                    napi,
                                    eth,
                                    f,
                                    items.as_mut_ptr().cast(),
                                    batch_start,
                                    n_valid,
                                    &mut redirects,
                                ));
                                n_valid = 0;
                            }
                            fe_os_rx_drop(dev);
                        }
                    }
                }
                if !handled {
                    if n_valid != 0 {
                        bytes = bytes.wrapping_add(commit_rx_batch(
                            napi,
                            eth,
                            f,
                            items.as_mut_ptr().cast(),
                            batch_start,
                            n_valid,
                            &mut redirects,
                        ));
                        n_valid = 0;
                    }
                    desc.add(1).write_volatile(arm);
                    batch_start = (idx_u32 + 1) & mask;
                }
            }
            if n_valid != 0 {
                bytes = bytes.wrapping_add(commit_rx_batch(
                    napi,
                    eth,
                    f,
                    items.as_mut_ptr().cast(),
                    batch_start,
                    n_valid,
                    &mut redirects,
                ));
            }
            cursor = (start + scanned as u32 - 1) & mask;
            done += scanned as i32;
            if scanned < cap {
                break;
            }
        }
        let dirty = if done != 0 {
            (*f.ring).cursor = cursor as u16;
            1
        } else {
            0
        };
        fe_os_rx_complete(eth, dirty, done as u32, bytes, redirects);
    }
    done
}

/// General RX poll for multi-ring/HWRRO, legacy/v1/v3, 36-bit DMA, or streaming rings.
#[cold]
#[inline(never)]
unsafe fn receive_slow(napi: Ptr, budget: i32, eth: Ptr) -> i32 {
    let mut cfg = MaybeUninit::uninit();
    let mut done = 0;
    let mut bytes = 0u32;
    let mut dirty = 0u32;
    let mut redirects = false;
    // SAFETY: caller provides live ring, C state, and unique cursor access.
    unsafe {
        fe_os_rx_config(eth, cfg.as_mut_ptr());
        let cfg = cfg.assume_init_ref();
        let state = AtomicUsize::from_ptr(cfg.state);
        let stride = cfg.stride_words as usize;
        let v3 = cfg.schema == 3;
        'poll: while done < budget {
            let mut n = 0;
            let (ring, idx, desc, ctrl) = loop {
                if n >= cfg.rings as usize {
                    break 'poll;
                }
                let ring = cfg.view(n);
                let idx = ((*ring.cursor as u32 + 1) & ring.mask) as usize;
                let desc = ring.desc.add(idx * stride);
                let ctrl = desc.add(1).read_volatile();
                if ctrl & DONE != 0 {
                    break (ring, idx, desc, ctrl);
                }
                n += 1;
            };
            dma_read_barrier();
            let mut addr_hi = ctrl & cfg.addr_mask;
            let word = desc.add(if v3 { 4 } else { 3 }).read_volatile();
            let mac = mac_index(cfg.schema, word);
            let dev = if mac < cfg.dev.len() as u32 {
                *cfg.dev.get_unchecked(mac as usize)
            } else {
                ptr::null_mut()
            };
            if !dev.is_null() && state.load(Ordering::Relaxed) & RESETTING == 0 {
                let length = (ctrl >> cfg.length_shift) & cfg.length_mask;
                let max = if ring.pool.is_null() {
                    ring.capacity
                } else {
                    ring.capacity.min(cfg.pool_limit)
                };
                if length > max || length < 14 {
                    fe_os_rx_drop(dev);
                } else if !ring.pool.is_null() {
                    let csum = if v3 { desc.add(2).read_volatile() } else { word };
                    let (foe_mask, reason_shift) = if v3 { (0x7fff, 18) } else { (0x3fff, 14) };
                    let foe = word & foe_mask;
                    let dsa = cfg.schema <= 1 && ctrl & VLAN != 0;
                    let dsa_port = if dsa {
                        (desc.add(2).read_volatile() >> 16) & 7
                    } else {
                        0
                    };
                    let flags = (u32::from(foe != foe_mask) * HAS_FOE)
                        | (u32::from(csum & cfg.csum_mask != 0) * CSUM)
                        | (u32::from((word >> reason_shift) & 0x1f == 0xf) * LEARN)
                        | (u32::from(dsa) * DSA_VLAN)
                        | (dsa_port << 8);
                    let slot = ring.data.add(idx);
                    let mut item = RxItem {
                        data: *slot,
                        slot: RxSlot {
                            meta: pack_meta(foe, flags, length, mac),
                        },
                    };
                    let res =
                        fe_os_rx_pool_batch(napi, eth, ring.ring, &mut item, 1, &mut redirects);
                    if !item.data.is_null() {
                        *slot = item.data;
                        let dma = item.slot.dma;
                        desc.write_volatile(dma as u32);
                        addr_hi = ((dma >> 32) as u32) & cfg.addr_mask;
                        bytes = bytes.wrapping_add(res);
                    }
                } else if let Some(buffer) = replacement_streaming(eth, &ring) {
                    let slot = ring.data.add(idx);
                    let data = *slot;
                    let dma = ((addr_hi as u64) << 32) | desc.read_volatile() as u64;
                    fe_os_rx_unmap(eth, dma, ring.capacity);
                    let skb = fe_os_rx_skb(data, ring.frag_size, length);
                    if skb.is_null() {
                        fe_os_rx_frag_free(data);
                        fe_os_rx_drop(dev);
                    }
                    *slot = buffer.data;
                    desc.write_volatile(buffer.dma as u32);
                    addr_hi = ((buffer.dma >> 32) as u32) & cfg.addr_mask;
                    if !skb.is_null() {
                        let csum = if v3 { desc.add(2).read_volatile() } else { word };
                        let (foe_mask, reason_shift) = if v3 { (0x7fff, 18) } else { (0x3fff, 14) };
                        let foe = word & foe_mask;
                        let dsa = cfg.schema <= 1 && ctrl & VLAN != 0;
                        let dsa_port = if dsa {
                            (desc.add(2).read_volatile() >> 16) & 7
                        } else {
                            0
                        };
                        let flags = (u32::from(foe != foe_mask) * HAS_FOE)
                            | (u32::from(csum & cfg.csum_mask != 0) * CSUM)
                            | (u32::from((word >> reason_shift) & 0x1f == 0xf) * LEARN)
                            | (u32::from(dsa) * DSA_VLAN)
                            | (dsa_port << 8);
                        let packet = Packet { foe, flags };
                        bytes =
                            bytes.wrapping_add(fe_os_rx_deliver(napi, eth, skb, dev, mac, packet));
                    }
                } else {
                    fe_os_rx_drop(dev);
                }
            }
            desc.add(1).write_volatile(ring.arm | addr_hi);
            *ring.cursor = idx as u16;
            dirty |= 1 << n;
            done += 1;
        }
        fe_os_rx_complete(eth, dirty, done as u32, bytes, redirects);
    }
    done
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_poll_rx(napi: Ptr, budget: i32, eth: Ptr) -> i32 {
    // SAFETY: RX NAPI owns consumer cursors and slots; ring storage,
    // device pointers, and DMA device remain live until napi_disable drains
    // this poll. The kernel supplies ring sizes, descriptor stride and
    // aligned pointers, initializing cfg.rings views before return.
    unsafe {
        if budget <= 0 {
            fe_os_rx_complete(eth, 0, 0, 0, false);
            return 0;
        }
        let mut fast = MaybeUninit::<RxFast>::uninit();
        if fe_os_rx_begin(eth, fast.as_mut_ptr()) {
            receive_fast(napi, budget, eth, fast.assume_init_ref())
        } else {
            receive_slow(napi, budget, eth)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mac_index;

    #[test]
    fn source_decoding_matches_legacy_and_v3_tables() {
        for source in 0u32..=15 {
            assert_eq!(
                mac_index(1, (source & 7) << 19),
                (source & 7).wrapping_sub(1)
            );
            assert_eq!(
                mac_index(2, (source & 7) << 19),
                (source & 7).wrapping_sub(1)
            );
            assert_eq!(
                mac_index(3, source << 26),
                match source {
                    2 => 1,
                    15 => 2,
                    _ => 0,
                }
            );
        }
    }
}

#[cfg(test)]
#[path = "../tests/rx-fixture.rs"]
mod fixture;
