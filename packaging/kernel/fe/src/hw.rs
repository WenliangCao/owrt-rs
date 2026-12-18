// SPDX-License-Identifier: GPL-2.0-only
//! Power, NETSYS initialization and recovery. Hardware constants follow
//! the pinned MediaTek register definitions, not host architecture guesses.

use crate::{
    Ptr, board::{Board, CLOCKS, Engine, Registers, ETH_OVERHEAD, fe_os_mac, fe_os_mtu, fe_os_hw},
    control, irq, link,
};
use core::ffi::{CStr, c_char};

unsafe extern "C" {
    fn fe_os_init_bit(eth: Ptr, set: bool) -> bool;
    fn fe_os_pm(eth: Ptr, enabled: bool) -> i32;
    fn fe_os_clock(eth: Ptr, index: u32, enabled: bool) -> i32;
    pub(crate) fn fe_os_coherent(eth: Ptr) -> bool;
    fn fe_os_ethsys(eth: Ptr) -> Ptr;
    fn fe_os_pins(eth: Ptr) -> Ptr;
    fn fe_os_device_reset(eth: Ptr) -> i32;
    fn fe_os_update(map: Ptr, offset: u32, mask: u32, val: u32) -> i32;
    fn fe_os_wait_reset(eth: Ptr) -> i32;
    fn fe_os_reset_failed(eth: Ptr, stage: i32, val: u32, bits: u32);
    fn fe_os_delay_us(usec: u32);
    fn fe_os_delay_ms(msec: u32);
    fn fe_os_usleep(min: u32, max: u32);
    fn msleep(msec: u32);
    fn fe_os_restore_pins(eth: Ptr);
    fn fe_os_monitor_owner(work: Ptr) -> Ptr;
    fn fe_os_reset_owner(work: Ptr) -> Ptr;
    fn fe_os_recovery_result(eth: Ptr, status: i32);
    pub(crate) fn fe_os_monitor_start(eth: Ptr);
    fn fe_os_monitor_pause(eth: Ptr);
    fn fe_os_reset_request(eth: Ptr);
    fn fe_os_resetting(eth: Ptr) -> bool;
    fn fe_os_reset_bit(eth: Ptr, set: bool);
    fn fe_os_timeout(eth: Ptr, dev: Ptr);
    fn fe_os_dump_title(title: *const c_char);
    fn fe_os_dump_page(page: u32);
    fn fe_os_dump_line(address: u32, a: u32, b: u32, c: u32, d: u32);
    fn fe_os_hang_read(eth: Ptr, index: &mut u32, counters: *mut u8);
    fn fe_os_hang_write(eth: Ptr, index: u32, counters: *const u8);
    fn fe_os_wed_owner(eth: Ptr) -> bool;
    fn fe_os_wed_lock();
    fn fe_os_link_page_lock(eth: Ptr);
    fn fe_os_link_page_unlock(eth: Ptr);
    fn fe_os_wed_unlock();
    fn fe_os_wed_handshake() -> bool;
    fn fe_os_wed_reset() -> i32;
    fn fe_os_wed_complete();
    fn regmap_write(map: Ptr, reg: u32, value: u32) -> i32;
    fn regmap_read(map: Ptr, reg: u32, value: &mut u32) -> i32;
    fn mtk_ppe_prepare_reset(ppe: Ptr) -> i32;
}

const RESET: u32 = 0x34;
const FE: u32 = 1 << 6;
const ETH: u32 = 1 << 23;
const IDLE_CHECK: u32 = 0x28;
const STATUS2: u32 = 0x08;
const FATAL: u32 = (1 << 8) | (7 << 12) | (3 << 18);

fn reset_lines(version: u8, ppe1: bool, ppe2: bool) -> u32 {
    // PPE0 moved by one bit each generation. V3 resets the WDMA triplet too.
    ETH | match version {
        1 => 1 << 31,
        2 => (1 << 30) | ((ppe1 as u32) << 31),
        _ => (7 << 24) | (1 << 29) | ((ppe1 as u32) << 30) | ((ppe2 as u32) << 31),
    }
}

fn lines(b: &Board) -> u32 {
    reset_lines(b.version, b.reset_ppe1(), b.reset_ppe2())
}

pub(crate) fn cold_reset(e: &Engine<'_>) -> Result<(), i32> {
    if e.soc.legacy() {
        // SAFETY: the legacy platform does not have an ethsys syscon.
        return checked(unsafe { fe_os_device_reset(e.raw) });
    }
    let mask = lines(e.soc) | FE;
    // SAFETY: activated clocks and registered syscon. Probe and recovery
    // are sleepable and no FE software owner is active during this sequence.
    unsafe {
        let map = fe_os_ethsys(e.raw);
        if e.soc.version >= 2 { checked(regmap_write(map, IDLE_CHECK, 0))?; }
        // A successful regmap write is not evidence that every requested
        // engine entered reset. Still release the lines and restore the
        // idle monitor on a failed assertion or readback.
        let mut val = 0;
        let assert = fe_os_update(map, RESET, mask, mask);
        fe_os_usleep(1000, 1100);
        let asserted = regmap_read(map, RESET, &mut val) == 0 && val & mask == mask;
        let release = fe_os_update(map, RESET, mask, !mask);
        fe_os_delay_ms(10);
        let released = regmap_read(map, RESET, &mut val) == 0 && val & mask == 0;
        if e.soc.version >= 2 {
            let enabled = if e.soc.version >= 3 { 0x6f8ff } else { 0x03ff_ffff };
            checked(regmap_write(map, IDLE_CHECK, enabled))?;
        }
        checked(assert)?;
        checked(release)?;
        if asserted && released { Ok(()) } else { Err(-5) }
    }
}

fn warm_reset(e: &Engine<'_>) -> Result<(), i32> {
    // SAFETY: radios and FE are quiescing; regmap access is synchronized.
    unsafe {
        let map = fe_os_ethsys(e.raw);
        if fe_os_update(map, RESET, FE, FE) != 0 || fe_os_wait_reset(e.raw) != 0 {
            return cold_reset(e);
        }
        let mask = lines(e.soc);
        let mut val = 0;
        let stage0 = fe_os_update(map, RESET, mask, mask);
        fe_os_delay_us(1);
        let failed = stage0 != 0 || regmap_read(map, RESET, &mut val) != 0 || val & mask != mask;
        if failed { fe_os_reset_failed(e.raw, 0, val, mask); }
        let all = mask | FE;
        let stage1 = fe_os_update(map, RESET, all, !all);
        fe_os_delay_us(1);
        if stage1 != 0 || regmap_read(map, RESET, &mut val) != 0 || val & all != 0 {
            fe_os_reset_failed(e.raw, 1, val, all);
            return cold_reset(e);
        }
        if failed { return cold_reset(e); }
    }
    Ok(())
}

pub(crate) fn checked(status: i32) -> Result<(), i32> {
    if status < 0 { Err(status) } else { Ok(()) }
}

fn power_off(e: &Engine<'_>, count: u32) {
    // SAFETY: count is the successfully enabled prefix, including optional
    // NULL clocks supported by the Linux clk_* API.
    unsafe {
        if fe_os_init_bit(e.raw, false) {
            for i in (0..count).rev() { fe_os_clock(e.raw, i, false); }
            fe_os_pm(e.raw, false);
        }
    }
}

pub(crate) fn shutdown(e: &Engine<'_>) { power_off(e, CLOCKS); }

pub(crate) fn activate(e: &Engine<'_>) -> Result<(), i32> {
    // SAFETY: before publication; only a successfully enabled prefix may
    // be rolled back. shutdown() is also valid after this returns an error.
    unsafe {
        if fe_os_init_bit(e.raw, true) { return Ok(()); }
        if let Err(rc) = checked(fe_os_pm(e.raw, true)) {
            fe_os_init_bit(e.raw, false); // no PM reference was acquired
            return Err(rc);
        }
        for i in 0..CLOCKS {
            let rc = fe_os_clock(e.raw, i, true);
            if rc != 0 {
                power_off(e, i);
                return Err(rc);
            }
        }
    }
    configure(e, false)
}

// An idle DMA engine is necessary but not sufficient to reopen: the
// post-reset coherence, pin, IRQ routing and PSE setup must also succeed.
pub(crate) fn recover(e: &Engine<'_>) -> bool {
    let result = configure(e, true);
    // SAFETY: called only from the reset worker under RTNL, after pausing
    // the monitor and every active MAC, before any resumption attempt.
    unsafe { fe_os_recovery_result(e.raw, result.err().unwrap_or(0)); }
    result.is_ok()
}

fn configure(e: &Engine<'_>, reset: bool) -> Result<(), i32> {
    // SAFETY: platform resources are mapped and clocks enabled. This
    // function runs only at probe or while restarting a stopped device.
    unsafe {
        let sys = fe_os_ethsys(e.raw);
        let coherence = || {
            if sys.is_null() { return Ok(()); }
            checked(fe_os_update(sys, 0x408, 7, if fe_os_coherent(e.raw) { 7 } else { 0 }))
        };
        // At boot the interconnect is set up before releasing the FE. On
        // recovery an old DMA domain can still own the descriptor mappings.
        if !reset { coherence()?; }
        if e.soc.legacy() {
            cold_reset(e)?;
            if reset && !control::reap(e) { return Err(-16); }
            irq::initialize(e);
            return Ok(());
        }
        msleep(100);
        if reset {
            link::with_mdio_quiet(e.raw, || {
                warm_reset(e)?;
                link::mtk_mdio_config(e.raw);
                Ok::<(), i32>(())
            })?;
            if !control::reap(e) { return Err(-16); }
            coherence()?;
        } else {
            cold_reset(e)?;
        }
        if e.soc.version >= 3 { e.update(0x124, 0, 1 << 4); }
        let pins = fe_os_pins(e.raw);
        if !pins.is_null() {
            for (reg, value) in [(0xf00, 0xa00), (0x4c0, 5), (0xed0, 0)] {
                checked(regmap_write(pins, reg, value))?;
            }
        }
        for (i, dev) in e.ports() {
            e.write(0x10100 + 0x100 * i, 1 << 15);
            link::mtk_set_mcr_max_rx(fe_os_mac(dev), fe_os_mtu(dev) + ETH_OVERHEAD);
        }
    }
    e.update(0x1400, 0, 1); // CPU special-tag parsing
    if e.soc.version == 1 {
        e.update(0x400, 0, 1);
        e.write(0x404, 1);
    }
    irq::initialize(e);
    for reg in [e.regs.pdma_group, e.regs.qdma_group] {
        e.write(reg, irq::TX_DONE);
        e.write(reg + 4, e.soc.rx_done);
    }
    e.write(0x20, 0x2102_1000);
    pse(e);
    Ok(())
}

fn pse(e: &Engine<'_>) {
    // PSE static watermark tables, indexed by hardware port pairs. MT7981
    // and MT7986 must share these, not MT7988's larger free-buffer pool.
    const INPUT: [u32; 8] = [
        0x001a_000e, 0x01ff_001a, 0x000e_01ff, 0x000e_000e,
        0x000e_000e, 0x000e_000e, 0x000e_000e, 0x000e_000e,
    ];
    const OUTPUT: [u32; 8] = [
        0x000f_000a, 0x001a_000f, 0x000f_001a, 0x01ff_000f,
        0x000f_000f, 0x0006_000f, 0x0006_0006, 0x0006_0006,
    ];
    match e.soc.version {
        1 => (),
        2 => {
            e.write(0x108, 0x300);
            e.write(0x110, 0x300);
            e.write(0x104, 0x01fa_01f4);
            for (base, words) in [(0x140, INPUT), (0x160, OUTPUT)] {
                for (idx, word) in words.iter().enumerate() {
                    e.write(base + 4 * idx as u32, *word);
                }
            }
            for reg in [0x1530, 0x164c, 0x1650, 0x1654, 0x1658, 0x165c] {
                e.write(reg, 4);
            }
        }
        _ => {
            e.write(0x10c, 0x000e_0001);
            let large = e.soc.ppes == 3;
            if large { e.write(0x15c, 0x0060_0009); }
            let ports = if large { 0x2300 } else { 0x100 };
            e.write(0x108, ports);
            for i in 0..u32::from(e.soc.ppes.min(3)) { e.write(0x110 + i * 4, ports); }
            if large {
                e.write(0x164c, 0x0800_0707);
                e.write(0x1650, 0x77);
            }
            if e.soc.esw() { e.update(0x500, 1 << 16, 0); }
            // Read-to-clear invalid power-on GDM3 MIB values.
            for word in 0..32 { e.read(e.regs.gdm1 + 0x100 + word * 4); }
        }
    }
}

fn dump(e: &Engine<'_>) {
    let r = e.regs;
    let block = |name: &CStr, base: u32, bytes: u32| {
        // SAFETY: literal section names are NUL-terminated, every row is
        // four aligned registers within the mapped MediaTek debug range.
        unsafe {
            fe_os_dump_title(name.as_ptr());
            for n in 0..bytes / 16 {
                let p = base + 16 * n;
                fe_os_dump_line(p, e.read(p), e.read(p + 4), e.read(p + 8), e.read(p + 12));
            }
        }
    };
    block(c"FE", 0, 0x600);
    block(c"FE", 0x1400, 0x300);
    block(c"ADMA", r.rx_ptr, 0x300);
    if e.soc.qdma() {
        e.write(r.page, 0);
        // SAFETY: same single-page QDMA aperture (16 queues) as the pinned driver.
        unsafe { fe_os_dump_page(e.read(r.page)); }
        block(c"QDMA", r.qtx, 0x100);
        e.write(r.page, 0);
        block(c"QDMA", r.qrx_ptr, 0x300);
    }
    if !e.soc.legacy() {
        block(c"WDMA0", r.wdma[0], 0x400);
        block(c"WDMA1", r.wdma[1], 0x400);
        if e.soc.version >= 3 { block(c"WDMA2", r.wdma[2], 0x400); }
    }
    block(c"PPE0", r.ppe_base + 0x200, 0x200);
    if e.soc.version >= 2 { block(c"PPE1", r.ppe_base + 0x600, 0x200); }
    if e.soc.version >= 3 { block(c"PPE2", r.ppe_base + 0xe00, 0x200); }
    block(c"GMAC", 0x10000, 0x300);
    if e.soc.version >= 3 {
        block(c"GMAC", 0x10300, 0x100);
        block(c"XGMAC0", 0x12000, 0x300);
        block(c"XGMAC1", 0x13000, 0x300);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hang { Wdma, Qdma, Adma, None }

fn sample(regs: &Registers, last: u32, mut read: impl FnMut(u32) -> u32) -> (u32, Hang) {
    let wd = regs.wdma[0];
    let index = read(wd + 0xc);
    let busy = read(wd + 0x204) & 2 != 0;
    let full = read(wd + 0x230) & 128 == 0;
    let oq = regs.pse_output;
    let free = read(oq) & 0x01ff_0000 == 0
        && read(oq + 4) & 0x1ff == 0 && read(oq + 0x10) & 0x01ff_0000 == 0;
    if index == last && busy && full && free { return (index, Hang::Wdma); }

    let stalled = read(regs.qtx + 0x234) != 0;
    let held = read(regs.qtx + 0x308) == 0;
    let gdm = [read(0x228) >> 16 != 0, read(0x22c) >> 16 != 0];
    let mac = [read(0x1010c) >> 24 != 1, read(0x1020c) >> 24 != 1];
    // These are counters. Preserve read order, including negative samples.
    let fc = [read(regs.gdm1 + 0x24), read(regs.gdm1 + 0x64)];
    if stalled && held && ((gdm[0] && mac[0] && fc[0] == 0) || (gdm[1] && mac[1] && fc[1] == 0)) {
        return (index, Hang::Qdma);
    }
    let waiting = read(oq) & 0x1ff != 0;
    let cdm = read(0x220) >> 16 != 0;
    let adma = read(regs.adma_debug) & 31 == 0 && read(regs.adma_debug) & 64 == 0;
    (index, if waiting && cdm && adma { Hang::Adma } else { Hang::None })
}

fn tick(counts: &mut [u8; 3], fault: Hang) -> bool {
    let n = match fault {
        Hang::Wdma => &mut counts[0],
        Hang::Qdma => &mut counts[1],
        Hang::Adma => &mut counts[2],
        Hang::None => { *counts = [0; 3]; return false; }
    };
    *n = n.wrapping_add(1);
    if *n > 2 { *n = 0; true } else { false }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_hw_reset_monitor_work(work: Ptr) {
    // SAFETY: single delayed worker, canceled synchronously before power-off.
    unsafe {
        let e = Engine::borrow(fe_os_monitor_owner(work));
        if !e.soc.legacy() && !fe_os_resetting(e.raw) {
            let mut last = 0;
            let mut counts = [0; 3];
            fe_os_hang_read(e.raw, &mut last, counts.as_mut_ptr());
            let (index, fault) = sample(e.regs, last, |offset| e.read(offset));
            let reset = tick(&mut counts, fault);
            fe_os_hang_write(e.raw, index, counts.as_ptr());
            if reset { fe_os_reset_request(e.raw); }
        }
        fe_os_monitor_start(e.raw);
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_tx_timeout(dev: Ptr, _: u32) {
    // SAFETY: the netdev watchdog pins dev and its parent until return.
    unsafe {
        let e = Engine::borrow(fe_os_hw(dev));
        if !fe_os_resetting(e.raw) && e.read(STATUS2) & FATAL != 0 {
            fe_os_timeout(e.raw, dev);
            fe_os_reset_request(e.raw);
        }
    }
}

fn ppe_link(e: &Engine<'_>, up: bool) {
    let mask = (1 << 11) | ((e.soc.reset_ppe1() as u32) << 12)
        | ((e.soc.reset_ppe2() as u32) << 4);
    let bits = if up { 0 } else { mask };
    e.update(0, mask, bits);
    if e.soc.version >= 3 { e.update(0x24, mask, bits); }
}

fn prepare(e: &Engine<'_>) {
    ppe_link(e, false);
    for ppe in e.ppes() {
        // SAFETY: reset owns RTNL and has stopped new FE forwarding.
        unsafe { mtk_ppe_prepare_reset(ppe); }
    }
    e.write(0x0c, 0);
    // SAFETY: the phylink workers can run outside RTNL. Serialize MCR
    // writes with MAC link callbacks until phylink_stop joins them.
    unsafe {
        fe_os_link_page_lock(e.raw);
        for reg in [0x10100, 0x10200] { e.update(reg, 1, 0); }
        fe_os_link_page_unlock(e.raw);
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_pending_work(work: Ptr) {
    // SAFETY: removal disables this work synchronously before releasing
    // resources. WED's bind mutex precedes RTNL. WLAN can drop RTNL: do
    // not carry any port pointers or snapshots across the WED callback.
    unsafe {
        let e = Engine::borrow(fe_os_reset_owner(work));
        fe_os_monitor_pause(e.raw);
        let supplier = fe_os_wed_owner(e.raw);
        if supplier { fe_os_wed_lock(); }
        control::rtnl_lock();
        fe_os_reset_bit(e.raw, true);
        dump(&e);
        if supplier && !fe_os_wed_handshake() { prepare(&e); }
        if !supplier || fe_os_wed_reset() == 0 {
            prepare(&e);
            let restart = control::pause(&e);
            fe_os_usleep(15000, 16000);
            fe_os_restore_pins(e.raw);
            let ready = recover(&e);
            control::resume(&e, restart, !ready);
            if ready { ppe_link(&e, true); }
        }
        fe_os_reset_bit(e.raw, false);
        if supplier { fe_os_wed_complete(); }
        control::rtnl_unlock();
        if supplier { fe_os_wed_unlock(); }
        fe_os_monitor_start(e.raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_selection() {
        assert_eq!(reset_lines(1, false, false), 0x8080_0000);
        assert_eq!(reset_lines(2, true, false), 0xc080_0000);
        assert_eq!(reset_lines(3, true, false), 0x6780_0000);
        assert_eq!(reset_lines(3, true, true), 0xe780_0000);
    }

    #[test]
    fn negative_sample_breaks_all_partial_hang_runs() {
        for first in [Hang::Wdma, Hang::Qdma, Hang::Adma] {
            let mut counts = [0; 3];
            assert!(!tick(&mut counts, first));
            assert!(!tick(&mut counts, first));
            assert!(!tick(&mut counts, Hang::None));
            assert_eq!(counts, [0; 3]);
            assert!(!tick(&mut counts, first));
            assert!(!tick(&mut counts, first));
            assert!(tick(&mut counts, first));
            assert_eq!(counts, [0; 3]);
        }
    }
}
