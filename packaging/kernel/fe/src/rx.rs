// SPDX-License-Identifier: GPL-2.0-only
//! PDMA receive ownership. The completed slot owns one buffer until a fully
//! allocated/mapped replacement exists. After that the retired buffer belongs
//! to exactly one of the stack, page pool, XDP TX, redirect, or the allocator.

use crate::Ptr;
use core::ptr;

#[repr(C)]
struct Config {
    rings: u32,
    max_macs: u32,
    schema: u32,
}

#[derive(Default)]
#[repr(C)]
struct Slot {
    data: Ptr,
    pool: Ptr,
    dma: u64,
    idx: u32,
    length: u32,
    capacity: u32,
    frag_size: u32,
    source: u32,
    foe: u32,
    dsa_port: u32,
    flags: u32,
}

#[derive(Default)]
#[repr(C)]
struct Buffer {
    data: Ptr,
    dma: u64,
}

unsafe extern "C" {
    fn fe_os_rx_config(eth: Ptr) -> Config;
    fn fe_os_rx_ring(eth: Ptr, ring: u32) -> Ptr;
    fn fe_os_rx_acquire(eth: Ptr, ring: Ptr, slot: &mut Slot) -> bool;
    fn fe_os_rx_dev(eth: Ptr, mac: u32) -> Ptr;
    fn fe_os_rx_pool_alloc(pool: Ptr, buffer: &mut Buffer) -> bool;
    fn fe_os_rx_frag_alloc(size: u32) -> Ptr;
    fn fe_os_rx_map(eth: Ptr, data: Ptr, len: u32, dma: &mut u64) -> bool;
    fn fe_os_rx_unmap(eth: Ptr, dma: u64, len: u32);
    fn fe_os_rx_frag_free(data: Ptr);
    fn fe_os_rx_drop(dev: Ptr);
    fn fe_os_rx_pool_ingest(eth: Ptr, ring: Ptr, slot: &Slot, dev: Ptr, redirect: &mut bool)
    -> Ptr;
    fn fe_os_rx_skb(data: Ptr, size: u32, len: u32) -> Ptr;
    fn fe_os_rx_deliver(napi: Ptr, eth: Ptr, skb: Ptr, dev: Ptr, mac: u32, slot: &Slot) -> u32;
    fn fe_os_rx_commit(eth: Ptr, ring: Ptr, slot: &Slot, replacement: *const Buffer);
    fn fe_os_rx_publish(eth: Ptr, dirty: u32);
    fn fe_os_rx_finish(eth: Ptr, done: u32, bytes: u32, redirect: bool);
    fn fe_os_rx_redirect(dev: Ptr, xdp: Ptr, prog: Ptr) -> i32;
    fn fe_os_rx_frame(xdp: Ptr) -> Ptr;
    fn mtk_xdp_submit_frame(eth: Ptr, frame: Ptr, dev: Ptr, dma_map: bool) -> i32;
    fn fe_os_rx_bad_action(dev: Ptr, prog: Ptr, act: u32);
    fn fe_os_rx_exception(dev: Ptr, prog: Ptr, act: u32);
}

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

fn mac_index(schema: u32, source: u32) -> u32 {
    if schema == 3 {
        match source {
            2 => 1,
            3 => 2,
            _ => 0,
        }
    } else {
        source.wrapping_sub(1)
    }
}

/// Reserve replacement before consuming the completed buffer. A null result
/// leaves the original descriptor and its mapping intact.
unsafe fn replacement(eth: Ptr, slot: &Slot) -> Option<Buffer> {
    let mut buffer = Buffer::default();
    // SAFETY: acquired slot binds its geometry and pool to the live engine.
    unsafe {
        if !slot.pool.is_null() {
            return fe_os_rx_pool_alloc(slot.pool, &mut buffer).then_some(buffer);
        }
        buffer.data = fe_os_rx_frag_alloc(slot.frag_size);
        if buffer.data.is_null() {
            return None;
        }
        if !fe_os_rx_map(eth, buffer.data, slot.capacity, &mut buffer.dma) {
            fe_os_rx_frag_free(buffer.data);
            return None;
        }
    }
    Some(buffer)
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_poll_rx(napi: Ptr, budget: i32, eth: Ptr) -> i32 {
    let mut done = 0;
    let mut bytes = 0u32;
    let mut dirty = 0u32;
    let mut redirects = false;
    // SAFETY: NAPI uniquely owns consumer cursors and slots; ring storage,
    // device pointers, and DMA device remain live until napi_disable drains
    // this poll. C observes descriptor DONE before reading hardware fields.
    unsafe {
        let config = fe_os_rx_config(eth);
        'poll: while done < budget {
            let mut slot = Slot::default();
            let mut n = 0;
            let ring = loop {
                if n >= config.rings {
                    break 'poll;
                }
                let candidate = fe_os_rx_ring(eth, n);
                if fe_os_rx_acquire(eth, candidate, &mut slot) {
                    break candidate;
                }
                n += 1;
            };
            let mac = mac_index(config.schema, slot.source);
            let dev = if mac < config.max_macs {
                fe_os_rx_dev(eth, mac)
            } else {
                ptr::null_mut()
            };
            let mut swapped = None;
            if !dev.is_null() {
                // All descriptor lengths are untrusted (including error frames).
                if slot.length > slot.capacity || slot.length < 14 {
                    fe_os_rx_drop(dev);
                } else if let Some(buffer) = replacement(eth, &slot) {
                    let skb = if !slot.pool.is_null() {
                        let mut redirect = false;
                        let skb = fe_os_rx_pool_ingest(eth, ring, &slot, dev, &mut redirect);
                        redirects |= redirect;
                        skb
                    } else {
                        fe_os_rx_unmap(eth, slot.dma, slot.capacity);
                        let skb = fe_os_rx_skb(slot.data, slot.frag_size, slot.length);
                        if skb.is_null() {
                            fe_os_rx_frag_free(slot.data);
                            fe_os_rx_drop(dev);
                        }
                        skb
                    };
                    if !skb.is_null() {
                        bytes =
                            bytes.wrapping_add(fe_os_rx_deliver(napi, eth, skb, dev, mac, &slot));
                    }
                    swapped = Some(buffer);
                } else {
                    fe_os_rx_drop(dev);
                }
            }
            let buffer = swapped.as_ref().map_or(ptr::null(), ptr::from_ref);
            fe_os_rx_commit(eth, ring, &slot, buffer);
            dirty |= 1 << n;
            done += 1;
        }
        if dirty != 0 {
            fe_os_rx_publish(eth, dirty);
        }
        fe_os_rx_finish(eth, done as u32, bytes, redirects);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::mac_index;

    #[test]
    fn source_decoding_matches_legacy_and_v3_tables() {
        for source in 0u32..=15 {
            assert_eq!(mac_index(1, source), source.wrapping_sub(1));
            assert_eq!(mac_index(2, source), source.wrapping_sub(1));
            assert_eq!(
                mac_index(3, source),
                [0, 0, 1, 2][if source < 4 { source as usize } else { 0 }]
            );
        }
    }
}

#[cfg(test)]
#[path = "rx_fixture.rs"]
mod fixture;
