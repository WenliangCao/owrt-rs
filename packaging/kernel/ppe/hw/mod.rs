// SPDX-License-Identifier: GPL-2.0-only
//! PPE ownership and the Linux DMA, MMIO and timing boundary.
//!
//! RTNL serializes lifecycle operations after probe. Before touching the table
//! or changing the clock, close the flow gate under the same BH lock used by
//! RX, stats and debugfs. Never hold that lock across a sleeping operation.

mod registers;

use core::ffi::c_void;
use core::ptr::{self, null_mut};
use registers::Reg;

const ENTRIES: usize = 16384;
const MIB_BYTES: usize = ENTRIES * 16;
const ENGINES: u32 = 3;

type Handle = *mut c_void;

#[repr(C)]
struct Layout {
    stride: u16,
    version: u8,
    ways: u8,
    accounting: bool,
    mt7621: bool,
}

impl Layout {
    fn valid(&self) -> bool {
        matches!(
            (self.version, self.stride, self.ways),
            (1, 80, 2) | (2, 96, 4) | (3, 128, 4)
        )
    }

    fn foe_bytes(&self) -> usize {
        ENTRIES * usize::from(self.stride)
    }
}

#[repr(C)]
#[derive(Default)]
struct Tables {
    foe: *mut u8,
    foe_dma: u64,
    mib_dma: u64,
}

#[repr(C)]
#[derive(Default)]
struct MibState {
    version: u8,
    pending: bool,
}

#[repr(C)]
struct Account {
    bytes: u64,
    packets: u64,
}

unsafe extern "C" {
    fn ppe_hw_new(eth: Handle, base: Handle) -> Handle;
    fn ppe_hw_at(eth: Handle, index: u32, take: bool) -> Handle;
    fn ppe_hw_layout(ppe: Handle) -> Layout;
    fn ppe_hw_l2_init(ppe: Handle) -> i32;
    fn ppe_hw_l2_destroy(ppe: Handle);
    fn ppe_hw_alloc_dma(ppe: Handle, mib: bool, bytes: usize) -> bool;
    fn ppe_hw_alloc_sw(ppe: Handle, accounting: bool, count: usize) -> bool;
    fn ppe_hw_free_dma(ppe: Handle, mib: bool, bytes: usize);
    fn ppe_hw_free_sw(ppe: Handle);
    fn ppe_hw_tables(ppe: Handle, tables: *mut Tables);
    fn ppe_hw_set_running(ppe: Handle, running: bool);
    fn ppe_hw_active(ppe: Handle) -> bool;
    fn ppe_hw_set_active(ppe: Handle, active: bool);
    fn ppe_hw_mib_pending(ppe: Handle) -> bool;
    fn ppe_hw_quarantine(ppe: Handle);
    fn ppe_hw_sleep(min: usize, max: usize);
    fn ppe_hw_read(ppe: Handle, reg: u32) -> u32;
    fn ppe_hw_write(ppe: Handle, reg: u32, value: u32);
    fn ppe_hw_wait(ppe: Handle, reg: u32, mask: u32, atomic: bool) -> i32;
    fn ppe_hw_account(ppe: Handle, index: u16, state: *mut MibState) -> *mut Account;
    fn ppe_hw_pending(ppe: Handle, pending: bool);
    fn mtk_ppe_debugfs_init(ppe: Handle, index: i32) -> i32;
    fn mtk_ppe_debugfs_remove(ppe: Handle);
}

// Callback-local handle. Only constructed from a live, pinned ppe_owner at
// the ABI boundary. No Rust references are formed into the shared C object.
struct Ppe(Handle);

impl Ppe {
    fn read(&self, reg: Reg) -> u32 {
        // SAFETY: Reg names an aligned word in this PPE's mapped window.
        unsafe { ppe_hw_read(self.0, reg as u32) }
    }

    fn write(&self, reg: Reg, value: u32) {
        // SAFETY: as above. writel orders preceding coherent table writes.
        unsafe { ppe_hw_write(self.0, reg as u32, value) };
    }

    fn wait_idle(&self) -> i32 {
        // SAFETY: stop/reset run in sleepable context with the clock enabled.
        unsafe { ppe_hw_wait(self.0, Reg::Global as u32, 1 << 31, false) }
    }

    fn reset_delay(&self) {
        // SAFETY: called only while preparing reset in process context.
        unsafe { ppe_hw_sleep(10000, 11000) };
    }

    fn drain_mib(&self, mask: u32) -> i32 {
        // SAFETY: lifecycle owner has closed the gate and can sleep while
        // waiting for a previously timed-out serial command to finish.
        if unsafe { ppe_hw_mib_pending(self.0) } {
            // SAFETY: clocks are still on and there are no concurrent users.
            unsafe { ppe_hw_wait(self.0, Reg::MibCommand as u32, mask, false) }
        } else {
            0
        }
    }

    fn wait_mib(&self, mask: u32) -> bool {
        // SAFETY: flow_lock excludes another serial read. Use atomic polling.
        unsafe { ppe_hw_wait(self.0, Reg::MibCommand as u32, mask, true) == 0 }
    }

    fn pending(&self, pending: bool) {
        // SAFETY: serialized by the same lock as the MIB command.
        unsafe { ppe_hw_pending(self.0, pending) };
    }

    fn tables(&self) -> Tables {
        let mut tables = Tables::default();
        // SAFETY: only copies metadata into a live stack slot, never dereferences DMA.
        unsafe { ppe_hw_tables(self.0, &mut tables) };
        tables
    }

    /// # Safety
    /// Exclusive ownership after successful L2 init. No outstanding software
    /// references. DMA must have stopped unless deliberately quarantined.
    unsafe fn release(self, layout: &Layout, quarantine: bool) {
        // SAFETY: allocation helpers retain the exact DMA handle and CPU address,
        // tolerate missing partial allocations, and clear pointers on release.
        unsafe {
            ppe_hw_l2_destroy(self.0);
            ppe_hw_free_sw(self.0);
            if quarantine {
                ppe_hw_quarantine(self.0);
            } else {
                ppe_hw_free_dma(self.0, true, MIB_BYTES);
                ppe_hw_free_dma(self.0, false, layout.foe_bytes());
            }
        }
    }
}

/// # Safety
/// Probe owns eth and its device-managed resources. base is the mapped PPE
/// window and remains live until after deinit. Runs in sleeping context.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_ppe_init(eth: Handle, base: Handle, index: i32) -> Handle {
    if eth.is_null() || base.is_null() || index as u32 >= ENGINES {
        return null_mut();
    }
    // SAFETY: the driver exclusively owns this unpublished instance during probe.
    let raw = unsafe { ppe_hw_new(eth, base) };
    if raw.is_null() {
        return raw;
    }
    let ppe = Ppe(raw);
    // SAFETY: devm zeroed the instance, including all partial-allocation slots.
    let layout = unsafe { ppe_hw_layout(raw) };
    // SAFETY: no previous L2 initialization or users of this instance.
    if !layout.valid() || unsafe { ppe_hw_l2_init(raw) } != 0 {
        return null_mut();
    }
    // SAFETY: validated stride and associativity bound each request. Coherent
    // DMA starts zeroed in Linux 6.12.112. No device owns these tables yet.
    let allocated = unsafe {
        ppe_hw_alloc_dma(raw, false, layout.foe_bytes())
            && ppe_hw_alloc_sw(raw, false, ENTRIES / usize::from(layout.ways))
            && (!layout.accounting
                || (ppe_hw_alloc_dma(raw, true, MIB_BYTES) && ppe_hw_alloc_sw(raw, true, ENTRIES)))
    };
    let tables = ppe.tables();
    // Both hardware base registers are 32-bit. Check the entire DMA span.
    let fits = |base: u64, bytes: usize| base <= (1u64 << 32) - bytes as u64;
    if !allocated
        || !fits(tables.foe_dma, layout.foe_bytes())
        || (layout.accounting && !fits(tables.mib_dma, MIB_BYTES))
    {
        // SAFETY: allocations were never published to hardware or other callers.
        unsafe { ppe.release(&layout, false) };
        return null_mut();
    }
    // SAFETY: publication is last. The flow gate stays closed until start.
    unsafe { mtk_ppe_debugfs_init(raw, index) };
    raw
}

/// # Safety
/// Called after unregistering all clients, while the MMIO clock and devres
/// are still live. Joins the remaining debugfs callbacks before releasing DMA.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_ppe_deinit(eth: Handle) {
    for i in 0..ENGINES {
        // SAFETY: exclusive removal takes each non-null slot exactly once.
        let raw = unsafe { ppe_hw_at(eth, i, true) };
        if raw.is_null() {
            continue;
        }
        // SAFETY: debugfs_remove joins readers. On timeout hardware may still
        // access the tables, whose allocations are outside automatic devres.
        unsafe {
            mtk_ppe_debugfs_remove(raw);
            let quarantine = ppe_hw_active(raw) && mtk_ppe_stop(raw) != 0;
            Ppe(raw).release(&ppe_hw_layout(raw), quarantine);
        }
    }
}

/// # Safety
/// First open under RTNL, before bringing up shared DMA. Retry an incomplete
/// stop before allowing any engine to reuse its old tables.
#[unsafe(no_mangle)]
unsafe extern "C" fn ppe_hw_ready(eth: Handle) -> i32 {
    for i in 0..ENGINES {
        // SAFETY: eth and all attached instances are pinned by the caller.
        let raw = unsafe { ppe_hw_at(eth, i, false) };
        // SAFETY: no engine is expected to be running before the first open.
        if !raw.is_null() && unsafe { ppe_hw_active(raw) } {
            // SAFETY: prior stop has already closed the flow gate.
            let err = unsafe { mtk_ppe_stop(raw) };
            if err != 0 {
                return err;
            }
        }
    }
    0
}

/// # Safety
/// RTNL, after ppe_hw_ready, before RX is enabled. Non-null PPEs come from
/// mtk_ppe_init. A stopped table has no device writers or software readers.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_ppe_start(raw: Handle) {
    // SAFETY: caller pins each attached instance and serializes lifecycle calls.
    if raw.is_null() || unsafe { ppe_hw_active(raw) } {
        return;
    }
    let ppe = Ppe(raw);
    // SAFETY: immutable SoC data validated during probe.
    let layout = unsafe { ppe_hw_layout(raw) };
    let tables = ppe.tables();
    // SAFETY: the entire coherent allocation is exclusively owned until publication.
    unsafe { tables.foe.write_bytes(0, layout.foe_bytes()) };
    if layout.mt7621 {
        // Skip the same 80-byte slots that straddle a 1 KiB boundary.
        for group in (0..ENTRIES).step_by(128) {
            for slot in [12, 25, 38, 51, 76, 89, 102] {
                let offset = (group + slot) * usize::from(layout.stride);
                // SAFETY: slot < 128. Both base and stride are word aligned.
                unsafe { tables.foe.add(offset).cast::<u32>().write(1 << 31) };
            }
        }
    }
    // SAFETY: take ownership before the first possible device access.
    unsafe { ppe_hw_set_active(raw, true) };
    let mib = (layout.accounting && tables.mib_dma != 0).then_some(tables.mib_dma as u32);
    ppe.configure(layout.version, tables.foe_dma as u32, mib);
    // SAFETY: the lock publishes the initialized hardware to all flow clients.
    unsafe { ppe_hw_set_running(raw, true) };
}

/// # Safety
/// Last close, reset, or removal in process context. RTNL or exclusive teardown
/// pins the instance. Hardware may still access IB1 until idle is acknowledged.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_ppe_stop(raw: Handle) -> i32 {
    if raw.is_null() {
        return 0;
    }
    let ppe = Ppe(raw);
    // SAFETY: draining under the BH lock excludes software users of the FOE table.
    unsafe { ppe_hw_set_running(raw, false) };
    // SAFETY: immutable, validated SoC data remains live.
    let stride = usize::from(unsafe { ppe_hw_layout(raw) }.stride);
    let table = ppe.tables().foe;
    for slot in 0..ENTRIES {
        // SAFETY: one aligned IB1 per allocated slot. No references to this
        // device-shared memory are formed. Subsequent writel orders these stores.
        unsafe { table.add(slot * stride).cast::<u32>().write_volatile(0) };
    }
    let err = ppe.disable();
    if err == 0 {
        // SAFETY: idle was observed and the engine is disabled. A timeout keeps
        // this flag set so a new open cannot silently overwrite the old table.
        unsafe { ppe_hw_set_active(raw, false) };
    }
    err
}

/// # Safety
/// First-stage FE reset under RTNL with live clocks and a pinned instance.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_ppe_prepare_reset(raw: Handle) -> i32 {
    if raw.is_null() {
        return -22; // -EINVAL
    }
    // SAFETY: wait for any in-flight flow/MIB transaction before changing timers.
    unsafe { ppe_hw_set_running(raw, false) };
    Ppe(raw).prepare_reset()
}

/// # Safety
/// The Ethernet driver holds RTNL, and the non-null PPE is mapped.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_ppe_update_mtu(raw: Handle, mtu: i32) {
    if !raw.is_null() {
        Ppe(raw).mtu(mtu);
    }
}

/// # Safety
/// Caller holds the running engine's flow lock through the cache pulse.
#[unsafe(no_mangle)]
unsafe extern "C" fn ppe_rs_cache_clear(raw: Handle) {
    Ppe(raw).clear_cache();
}

/// # Safety
/// Caller holds flow_lock for the entire lifetime of the returned pointer.
#[unsafe(no_mangle)]
unsafe extern "C" fn ppe_rs_acct_data(raw: Handle, index: u16) -> *mut Account {
    if usize::from(index) >= ENTRIES {
        return null_mut();
    }
    // SAFETY: index fits any initialized table. State query is optional.
    unsafe { ppe_hw_account(raw, index, ptr::null_mut()) }
}

/// # Safety
/// Caller holds the running engine's flow_lock for the MIB transaction and
/// every subsequent dereference of the returned pointer.
#[unsafe(no_mangle)]
unsafe extern "C" fn mtk_ppe_mib_entry_read(raw: Handle, index: u16) -> *mut Account {
    if usize::from(index) >= ENTRIES {
        return null_mut();
    }
    let mut state = MibState::default();
    // SAFETY: valid index, exclusive stack output and a lock-protected accumulator.
    let acct = unsafe { ppe_hw_account(raw, index, &mut state) };
    if let Some((bytes, packets)) =
        Ppe(raw).collect(index, state.version, state.pending, !acct.is_null())
    {
        // SAFETY: collect only succeeds for a present slot. No other software
        // can touch this CPU-only table while the caller holds flow_lock.
        unsafe {
            (*acct).bytes = (*acct).bytes.wrapping_add(bytes);
            (*acct).packets = (*acct).packets.wrapping_add(packets);
        }
    }
    acct
}
