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

#[derive(Default)]
#[repr(C)]
struct Buffer {
    data: Ptr,
    dma: u64,
}

unsafe extern "C" {
    fn fe_os_rx_config(eth: Ptr, out: *mut Config);
    fn fe_os_rx_pool_alloc(pool: Ptr) -> Buffer;
    fn fe_os_rx_frag_alloc(size: u32) -> Ptr;
    fn fe_os_rx_map(eth: Ptr, data: Ptr, len: u32, dma: &mut u64) -> bool;
    fn fe_os_rx_unmap(eth: Ptr, dma: u64, len: u32);
    fn fe_os_rx_frag_free(data: Ptr);
    fn fe_os_rx_drop(dev: Ptr);
    fn fe_os_rx_pool_ingest(
        eth: Ptr,
        ring: Ptr,
        data: Ptr,
        length: u32,
        dev: Ptr,
        redirect: &mut bool,
    ) -> Ptr;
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

/// Reserve replacement before consuming the completed buffer. A null result
/// leaves the original descriptor and its mapping intact.
unsafe fn replacement<const FAST: bool>(eth: Ptr, ring: &Ring) -> Option<Buffer> {
    let mut buffer = Buffer::default();
    // SAFETY: NAPI owns the ring; the snapshot binds geometry and pool.
    unsafe {
        if FAST || !ring.pool.is_null() {
            let buf = fe_os_rx_pool_alloc(ring.pool);
            return (!buf.data.is_null()).then_some(buf);
        }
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

/// NAPI holds every snapshot lease for the complete invocation. FAST is
/// selected only for an ordinary, 32-bit NETSYS v2 pool on a single ring.
unsafe fn receive<const FAST: bool>(napi: Ptr, budget: i32, eth: Ptr, cfg: &Config) -> i32 {
    let mut done = 0;
    let mut bytes = 0u32;
    let mut dirty = 0u32;
    let mut redirects = false;
    // SAFETY: caller provides live ring, C state, and unique cursor access.
    unsafe {
        let state = AtomicUsize::from_ptr(cfg.state);
        let stride = cfg.stride_words as usize;
        let first = cfg.view(0);
        let mut cursor = *first.cursor as u32;
        let fast_limit = first.capacity.min(cfg.pool_limit);
        'poll: while done < budget {
            let mut n = 0;
            let (ring, idx, desc, ctrl) = if FAST {
                let idx = ((cursor + 1) & first.mask) as usize;
                let desc = first.desc.add(idx * stride);
                let ctrl = desc.add(1).read_volatile();
                if ctrl & DONE == 0 {
                    break;
                }
                (first, idx, desc, ctrl)
            } else {
                loop {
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
                }
            };
            dma_read_barrier();
            let mut addr_hi = if FAST { 0 } else { ctrl & cfg.addr_mask };
            let v3 = !FAST && cfg.schema == 3;
            let word = desc.add(if v3 { 4 } else { 3 }).read_volatile();
            let mac = mac_index(if FAST { 2 } else { cfg.schema }, word);
            let dev = if mac < cfg.dev.len() as u32 {
                *cfg.dev.get_unchecked(mac as usize)
            } else {
                ptr::null_mut()
            };
            if !dev.is_null() && state.load(Ordering::Relaxed) & RESETTING == 0 {
                let length = (ctrl >> cfg.length_shift) & cfg.length_mask;
                let max = if FAST {
                    fast_limit
                } else if ring.pool.is_null() {
                    ring.capacity
                } else {
                    ring.capacity.min(cfg.pool_limit)
                };
                if length > max || length < 14 {
                    fe_os_rx_drop(dev);
                } else if let Some(buffer) = replacement::<FAST>(eth, &ring) {
                    let data = *ring.data.add(idx);
                    let skb = if FAST || !ring.pool.is_null() {
                        fe_os_rx_pool_ingest(eth, ring.ring, data, length, dev, &mut redirects)
                    } else {
                        let dma = ((addr_hi as u64) << 32) | desc.read_volatile() as u64;
                        fe_os_rx_unmap(eth, dma, ring.capacity);
                        let skb = fe_os_rx_skb(data, ring.frag_size, length);
                        if skb.is_null() {
                            fe_os_rx_frag_free(data);
                            fe_os_rx_drop(dev);
                        }
                        skb
                    };

                    *ring.data.add(idx) = buffer.data;
                    desc.write_volatile(buffer.dma as u32);
                    if !FAST {
                        addr_hi = ((buffer.dma >> 32) as u32) & cfg.addr_mask;
                    }
                    if !skb.is_null() {
                        let csum = if v3 {
                            desc.add(2).read_volatile()
                        } else {
                            word
                        };
                        let (foe_mask, reason_shift) = if v3 { (0x7fff, 18) } else { (0x3fff, 14) };
                        let foe = word & foe_mask;
                        let dsa = !FAST && cfg.schema <= 1 && ctrl & VLAN != 0;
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
            // The MMIO doorbell is the producer handoff. No device
            // observes the returned slot until publish's store barrier.
            desc.add(1).write_volatile(ring.arm | addr_hi);
            if FAST {
                cursor = idx as u32;
            } else {
                *ring.cursor = idx as u16;
                dirty |= 1 << n;
            }
            done += 1;
        }
        if FAST && done != 0 {
            *first.cursor = cursor as u16;
            dirty = 1;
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
        let mut cfg = MaybeUninit::uninit();
        fe_os_rx_config(eth, cfg.as_mut_ptr());
        let cfg = cfg.assume_init_ref();
        if cfg.rings == 1
            && cfg.schema == 2
            && cfg.addr_mask == 0
            && !(*cfg.ring[0]).pool.is_null()
        {
            receive::<true>(napi, budget, eth, cfg)
        } else {
            receive::<false>(napi, budget, eth, cfg)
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
