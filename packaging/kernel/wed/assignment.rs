// SPDX-License-Identifier: GPL-2.0-only
//! Select a hardware slot without publishing a binding. Linux snapshots all
//! three under hw_lock and commits the returned flow ID under the same lock.

#[repr(C)]
pub(crate) struct Slots {
    version: [u8; 3], // zero means absent
    unavailable: u8,  // occupied or isolated
}

/// AXI uses the first free engine. PCI must have a local engine, and only
/// later generations can borrow a different one if the local engine is busy.
#[unsafe(no_mangle)]
extern "C" fn wed_rs_assign(slots: Slots, domain: i32, generation: u32) -> i32 {
    let first_free = || {
        slots
            .version
            .iter()
            .enumerate()
            .position(|(i, &v)| v != 0 && slots.unavailable & (1 << i) == 0)
    };
    let index = match domain {
        -1 => first_free(),
        0 | 1 => {
            let i = domain as usize;
            match slots.version[i] {
                0 => None,
                _ if slots.unavailable & (1 << i) == 0 => Some(i),
                1 => None,
                _ => first_free(),
            }
        }
        _ => None,
    };
    let Some(index) = index else { return -19 }; // ENODEV
    // A late PPE destroy must never match a new binding in the same slot.
    // Reserve the sign bit for errno and the low two bits for the slot.
    if generation >= (i32::MAX as u32 >> 2) {
        return -75; // EOVERFLOW
    }
    (((generation + 1) << 2) | index as u32) as i32
}
