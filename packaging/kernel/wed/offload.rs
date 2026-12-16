// SPDX-License-Identifier: GPL-2.0-only
//! mt76 RX hints and TC block lifetime. Linux owns the block callback and
//! serializes setup against command dispatch with its per-block write lock.
use super::Raw;

// Checked against the pinned kernel headers by bridge.c.
const TC_SETUP_CLSFLOWER: u32 = 3;
const TC_SETUP_BLOCK: u32 = 6;
const TC_SETUP_FT: u32 = 15;
const FLOW_BLOCK_BIND: i32 = 0;
const FLOW_BLOCK_UNBIND: i32 = 1;
const HIT_UNBIND_RATE_REACHED: u32 = 0x0f;
const EOPNOTSUPP: i32 = -95;

unsafe extern "C" {
    fn wed_linux_ppe_rx(dev: Raw, skb: Raw, hash: u16);
    fn wed_linux_tc_lookup(dev: Raw, port: Raw, block: Raw, cb: *mut Raw) -> i32;
    fn wed_linux_tc_publish(dev: Raw, port: Raw, block: Raw) -> i32;
    fn wed_linux_tc_get(cb: Raw) -> i32;
    fn wed_linux_tc_put(cb: Raw) -> u32;
    fn wed_linux_tc_remove(cb: Raw, block: Raw);
    fn wed_linux_tc_flower(binding: Raw, data: Raw) -> i32;
}

#[unsafe(no_mangle)]
unsafe extern "C" fn wed_rs_ppe_check(dev: Raw, skb: Raw, reason: u32, hash: u32) {
    // mt76 supplies a 15-bit index. Even a miss outside the FOE table
    // updates the Ethernet protocol before the PPE checks the table bound.
    if reason == HIT_UNBIND_RATE_REACHED
        && !skb.is_null()
        && let Ok(index) = u16::try_from(hash)
    {
        // SAFETY: RX lends a mutable skb and a live attachment for this call.
        // Linux linearizes the header before reading it. No pointers escape.
        unsafe { wed_linux_ppe_rx(dev, skb, index) };
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn wed_rs_tc_command(kind: u32, data: Raw, binding: Raw) -> i32 {
    if kind != TC_SETUP_CLSFLOWER || binding.is_null() {
        return EOPNOTSUPP;
    }
    // SAFETY: only flower carries flow_cls_offload. Linux pins the binding
    // during dispatch. Last unbind disarms it before deletion playback.
    unsafe { wed_linux_tc_flower(binding, data) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn wed_rs_setup_tc(dev: Raw, port: Raw, kind: u32, block: Raw) -> i32 {
    if !matches!(kind, TC_SETUP_BLOCK | TC_SETUP_FT) {
        return EOPNOTSUPP;
    }
    let mut cb = core::ptr::null_mut();
    // SAFETY: both accepted types supply flow_block_offload. The setup
    // lock pins the result until removal. Linux owns the device and port
    // through unbind, and frees the callback after playback or rollback.
    unsafe {
        match wed_linux_tc_lookup(dev, port, block, &mut cb) {
            FLOW_BLOCK_BIND if cb.is_null() => wed_linux_tc_publish(dev, port, block),
            FLOW_BLOCK_BIND => wed_linux_tc_get(cb),
            FLOW_BLOCK_UNBIND if cb.is_null() => -2, // ENOENT
            FLOW_BLOCK_UNBIND => {
                if wed_linux_tc_put(cb) == 0 {
                    wed_linux_tc_remove(cb, block);
                }
                0
            }
            _ => EOPNOTSUPP,
        }
    }
}
