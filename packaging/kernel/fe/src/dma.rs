// SPDX-License-Identifier: GPL-2.0-only
//! MediaTek PDMA/QDMA allocation, publication and quiescence.

use crate::Ptr;
use core::mem::MaybeUninit;

#[repr(C)]
struct Config {
    qdma: u32,
    sram: u32,
    hwlro: u32,
    page_pool: u32,
    fq_count: u32,
    fq_chunk: u32,
    fq_page: u32,
    tx_count: u32,
    rx_count: u32,
    lro_count: u32,
    rx_rings: u32,
    tx_queues: u32,
    netdevs: u32,
    tx_stride: u32,
    rx_stride: u32,
    fq_head: u32,
    fq_tail: u32,
    fq_count_reg: u32,
    fq_blen: u32,
    tx_ctx: u32,
    tx_dtx: u32,
    tx_crx: u32,
    tx_drx: u32,
    qtx_cfg: u32,
    qtx_sch: u32,
    qtx_offset: u32,
    qtx_rate_reg: u32,
    qtx_threshold: u32,
    qtx_rate: u32,
    qtx_schedule: u32,
    p_tx_ptr: u32,
    p_tx_count: u32,
    p_tx_ctx: u32,
    p_tx_reset_bit: u32,
    p_rx: [u32; 4],
    q_rx: [u32; 4],
    rx_offset: u32,
    rx_reset_base: u32,
    fc_reg: u32,
    hred_reg: u32,
    fc: u32,
    q_glo: u32,
    p_glo: u32,
    q_set: u32,
    q_clr: u32,
    p_qset: u32,
    p_set: u32,
}

#[repr(C)]
struct LroConfig {
    dw1: u32,
    dw2: u32,
    dw3: u32,
    ring_stride: u32,
    val1: u32,
    val2: u32,
    val3: u32,
    ctrl0: u32,
    ctrl2: u32,
    ctrl3: u32,
    score: u32,
    timer: u32,
    val_ctrl0: u32,
    val_ctrl2: u32,
    val_ctrl3: u32,
    val_score: u32,
    val_timer: u32,
    relinquish: u32,
    busy: u32,
    enabled: u32,
}

const _: () = assert!(core::mem::size_of::<Config>() == 53 * 4);

const _: () = assert!(core::mem::size_of::<LroConfig>() == 20 * 4);

unsafe extern "C" {
    fn mtk_r32(eth: Ptr, reg: u32) -> u32;
    fn mtk_w32(eth: Ptr, val: u32, reg: u32);
    fn fe_os_dma_config(eth: Ptr, cfg: *mut Config);
    fn fe_os_dma_wait_init(eth: Ptr, reg: u32) -> i32;
    fn fe_os_dma_disable(eth: Ptr, reg: u32);
    fn fe_os_dma_busy(eth: Ptr, reg: u32) -> bool;
    fn fe_os_dma_sleep();
    fn fe_os_dma_publish();
    fn fe_os_dma_fq_ring(eth: Ptr, sram: bool, bytes: u32, phys: *mut u64) -> bool;
    fn fe_os_dma_fq_destroy(eth: Ptr, sram: bool, bytes: u32);
    fn fe_os_dma_fq_map(eth: Ptr, chunk: u32, bytes: u32, output: *mut u64) -> bool;
    fn fe_os_dma_fq_unmap(eth: Ptr, chunk: u32, bytes: u32);
    fn fe_os_dma_fq_slot(eth: Ptr, offset: u32, addr: u64, next: u32);
    fn fe_os_dma_tx_alloc(
        eth: Ptr,
        sram: bool,
        count: u32,
        bytes: u32,
        sram_offset: u32,
        phys: *mut u64,
    ) -> bool;
    fn fe_os_dma_pdma_tx_alloc(eth: Ptr, bytes: u32, phys: *mut u64) -> bool;
    fn fe_os_dma_tx_slot(eth: Ptr, offset: u32, next: u32);
    fn fe_os_dma_pdma_tx_slot(eth: Ptr, idx: u32);
    fn fe_os_dma_tx_finalize(eth: Ptr, last_offset: u32);
    fn fe_os_dma_tx_slots(eth: Ptr) -> u32;
    fn fe_os_dma_rx_slots(ring: Ptr) -> u32;
    fn fe_os_dma_tx_release_slot(eth: Ptr, idx: u32);
    fn fe_os_dma_tx_destroy(eth: Ptr, sram: bool, bytes: u32);
    fn fe_os_dma_netdev(eth: Ptr, idx: u32) -> Ptr;
    fn fe_os_dma_reset_queue(dev: Ptr, queue: u32);
    fn fe_os_dma_lro_frag(gfp: u32) -> Ptr;
    fn fe_os_dma_pool_get(pp: Ptr, dma_addr: Ptr, gfp: u32) -> Ptr;
    fn fe_os_dma_pool_put(pool: Ptr, data: Ptr, napi: bool);
    fn fe_os_dma_frag_put(data: Ptr);
    fn fe_os_dma_pool(ring: Ptr) -> Ptr;
    fn fe_os_dma_rx_alloc_table(eth: Ptr, ring: u32, qdma: bool, lro: bool, count: u32) -> i32;
    fn fe_os_dma_rx_pool_create(eth: Ptr, ring: u32, qdma: bool, count: u32) -> i32;
    fn fe_os_dma_rxq_register(eth: Ptr, ring: u32, qdma: bool) -> i32;
    fn fe_os_dma_rxq_set_pool(eth: Ptr, ring: u32, qdma: bool) -> i32;
    fn fe_os_dma_rx_alloc_desc(
        eth: Ptr,
        ring: u32,
        qdma: bool,
        bytes: u32,
        sram: bool,
        offset: u32,
        phys: *mut u64,
    ) -> bool;
    fn fe_os_dma_rx_pool_slot(eth: Ptr, ring: u32, qdma: bool, phys: *mut u64) -> Ptr;
    fn fe_os_dma_rx_needs_large_frag(eth: Ptr, ring: u32, qdma: bool) -> bool;
    fn fe_os_dma_rx_alloc_frag(eth: Ptr, ring: u32, qdma: bool) -> Ptr;
    fn fe_os_dma_rx_map(eth: Ptr, ring: u32, qdma: bool, p: Ptr, phys: *mut u64) -> bool;
    fn fe_os_dma_rx_slot(eth: Ptr, ring: u32, qdma: bool, idx: u32, phys: u64, p: Ptr);
    fn fe_os_dma_rx_finalize(eth: Ptr, ring: u32, qdma: bool, ptr: u32);
    fn fe_os_dma_rx_take_slot(eth: Ptr, ring: u32, qdma: bool, idx: u32) -> Ptr;
    fn fe_os_dma_rx_unmap(eth: Ptr, ring: u32, qdma: bool, idx: u32);
    fn fe_os_dma_rx_ring(eth: Ptr, ring: u32, qdma: bool) -> Ptr;
    fn fe_os_dma_rx_destroy(eth: Ptr, ring: u32, qdma: bool, sram: bool, bytes: u32);
    fn fe_os_dma_alloc_lro_process() -> Ptr;
    fn fe_os_dma_lro_config(cfg: *mut LroConfig);
}

const ENOMEM: i32 = -12;
const EBUSY: i32 = -16;
const EOVERFLOW: i32 = -75;

// Descriptor links and ring base registers remain 32-bit on SoCs whose
// payload buffers have 36-bit addresses. Validate the highest address a
// caller will encode before publishing any descriptor or base register.
fn ring_addr(phys: u64, extent: u32) -> Result<u32, i32> {
    let end = phys.checked_add(u64::from(extent)).ok_or(EOVERFLOW)?;
    if end > u64::from(u32::MAX) {
        return Err(EOVERFLOW);
    }
    Ok(phys as u32)
}

/// The same plan drives mapping and rollback, including a partial final chunk.
fn chunks(count: u32, chunk: u32) -> impl Iterator<Item = (u32, u32, u32)> {
    (0..core::num::NonZeroU32::new(chunk).map_or(0, |n| count.div_ceil(n.get()))).map(move |i| {
        let start = i * chunk;
        (i, start, chunk.min(count - start))
    })
}

/// Access only during probe/open/close/reset with the FE control path serialized.
/// The C caller also retains the struct and its immutable SoC profile.
struct Device {
    eth: Ptr,
    c: Config,
}

#[derive(Clone, Copy)]
enum RxRing {
    Qdma,
    Pdma(u32),
}

impl Device {
    unsafe fn new(eth: Ptr) -> Self {
        let mut c = MaybeUninit::uninit();
        // SAFETY: caller provides a live, serialized FE; the helper sets all fields.
        unsafe {
            fe_os_dma_config(eth, c.as_mut_ptr());
            Self {
                eth,
                c: c.assume_init(),
            }
        }
    }

    fn write(&self, reg: u32, val: u32) {
        // SAFETY: registers come from the probed SoC map; Device cannot outlive FE.
        unsafe { mtk_w32(self.eth, val, reg) }
    }

    fn read(&self, reg: u32) -> u32 {
        // SAFETY: same MMIO lifetime/offset rules as write().
        unsafe { mtk_r32(self.eth, reg) }
    }

    fn init_fq(&self) -> Result<(), i32> {
        let c = &self.c;
        let mut phys = 0;
        // SAFETY: QDMA only, before enabling DMA. All published allocations are
        // tracked by linux state fields and are reclaimed by free().
        unsafe {
            if !fe_os_dma_fq_ring(self.eth, c.sram != 0, c.fq_count * c.tx_stride, &mut phys) {
                return Err(ENOMEM);
            }
            ring_addr(phys, c.fq_count * c.tx_stride)?;
            for (chunk, base, n) in chunks(c.fq_count, c.fq_chunk) {
                let mut dma = 0;
                if !fe_os_dma_fq_map(self.eth, chunk, n * c.fq_page, &mut dma) {
                    return Err(ENOMEM);
                }
                for i in 0..n {
                    let idx = base + i;
                    fe_os_dma_fq_slot(
                        self.eth,
                        idx * c.tx_stride,
                        dma + u64::from(i * c.fq_page),
                        (phys + u64::from((idx + 1) * c.tx_stride)) as u32,
                    );
                }
            }
            fe_os_dma_publish();
        }
        self.write(c.fq_head, phys as u32);
        self.write(
            c.fq_tail,
            (phys + u64::from((c.fq_count - 1) * c.tx_stride)) as u32,
        );
        self.write(c.fq_count_reg, (c.fq_count << 16) | c.fq_count);
        self.write(c.fq_blen, c.fq_page << 16);
        Ok(())
    }

    fn init_tx(&self) -> Result<(), i32> {
        let c = &self.c;
        let mut phys = 0;
        let mut pdma_phys = 0;
        let bytes = c.tx_count * c.tx_stride;
        let tail = bytes - c.tx_stride;
        // SAFETY: serialized and DMA disabled, with offsets bounded by count
        // and stride provided by the original SoC profile.
        unsafe {
            if !fe_os_dma_tx_alloc(
                self.eth,
                c.sram != 0,
                c.tx_count,
                bytes,
                c.fq_count * c.tx_stride,
                &mut phys,
            ) {
                return Err(ENOMEM);
            }
            ring_addr(phys, tail)?;
            for i in 0..c.tx_count {
                let next = if i + 1 == c.tx_count {
                    0
                } else {
                    (i + 1) * c.tx_stride
                };
                fe_os_dma_tx_slot(self.eth, i * c.tx_stride, (phys + u64::from(next)) as u32);
            }
            if c.qdma == 0 {
                if !fe_os_dma_pdma_tx_alloc(self.eth, bytes, &mut pdma_phys) {
                    return Err(ENOMEM);
                }
                ring_addr(pdma_phys, tail)?;
                for i in 0..c.tx_count {
                    fe_os_dma_pdma_tx_slot(self.eth, i);
                }
            }
            fe_os_dma_tx_finalize(self.eth, tail);
            fe_os_dma_publish();
        }
        if c.qdma != 0 {
            self.write(c.tx_ctx, phys as u32);
            self.write(c.tx_dtx, phys as u32);
            let tail = (phys + u64::from(tail)) as u32;
            self.write(c.tx_crx, tail);
            self.write(c.tx_drx, tail);
            for queue in 0..c.tx_queues {
                let ofs = queue * c.qtx_offset;
                self.write(c.qtx_cfg + ofs, c.qtx_threshold);
                self.write(c.qtx_sch + ofs, c.qtx_schedule);
            }
            self.write(c.qtx_rate_reg, c.qtx_rate);
            if c.page_pool != 0 {
                self.write(c.qtx_rate_reg + 4, c.qtx_rate);
            }
        } else {
            self.write(c.p_tx_ptr, pdma_phys as u32);
            self.write(c.p_tx_count, c.tx_count);
            self.write(c.p_tx_ctx, 0);
            self.write(c.p_rx[3], c.p_tx_reset_bit);
        }
        Ok(())
    }

    fn rx_args(&self, ring: RxRing) -> (u32, bool, bool, bool, u32, [u32; 4]) {
        let c = &self.c;
        match ring {
            RxRing::Qdma => (0, true, false, false, c.rx_count, c.q_rx),
            RxRing::Pdma(0) => (0, false, false, c.sram != 0, c.rx_count, c.p_rx),
            RxRing::Pdma(n) => (n, false, true, false, c.lro_count, c.p_rx),
        }
    }

    fn init_rx(&self, ring: RxRing) -> Result<(), i32> {
        let (id, qdma, lro, sram, count, [base, count_reg, cpu, reset]) = self.rx_args(ring);
        let c = &self.c;
        let mut phys = 0;
        let offset = id * c.rx_offset;
        // SAFETY: caller configures each SoC ring once while DMA is disabled.
        // Each populated slot is stored only after successful mapping; rollback
        // uses the original size even when an intermediate allocation fails.
        unsafe {
            status(fe_os_dma_rx_alloc_table(self.eth, id, qdma, lro, count))?;
            if c.page_pool != 0 {
                status(fe_os_dma_rx_pool_create(self.eth, id, qdma, count))?;
                status(fe_os_dma_rxq_register(self.eth, id, qdma))?;
                status(fe_os_dma_rxq_set_pool(self.eth, id, qdma))?;
            }
            if !fe_os_dma_rx_alloc_desc(
                self.eth,
                id,
                qdma,
                count * c.rx_stride,
                sram,
                c.tx_count * c.tx_stride * (id + 1),
                &mut phys,
            ) {
                return Err(ENOMEM);
            }
            ring_addr(phys, (count - 1) * c.rx_stride)?;
            let large_frag = c.page_pool == 0 && fe_os_dma_rx_needs_large_frag(self.eth, id, qdma);
            for i in 0..count {
                let mut dma = 0;
                let data = if c.page_pool != 0 {
                    fe_os_dma_rx_pool_slot(self.eth, id, qdma, &mut dma)
                } else if large_frag {
                    fe_os_dma_alloc_lro_process()
                } else {
                    fe_os_dma_rx_alloc_frag(self.eth, id, qdma)
                };
                if data.is_null() {
                    return Err(ENOMEM);
                }
                if c.page_pool == 0 && !fe_os_dma_rx_map(self.eth, id, qdma, data, &mut dma) {
                    fe_os_dma_frag_put(data);
                    return Err(ENOMEM);
                }
                fe_os_dma_rx_slot(self.eth, id, qdma, i, dma, data);
            }
            fe_os_dma_rx_finalize(self.eth, id, qdma, cpu + offset);
            fe_os_dma_publish();
        }
        self.write(base + offset, phys as u32);
        self.write(count_reg + offset, count);
        self.write(reset, c.rx_reset_base << id);
        self.write(cpu + offset, count - 1);
        Ok(())
    }

    fn lro_config() -> LroConfig {
        let mut c = MaybeUninit::uninit();
        // SAFETY: no device data; helper unconditionally assigns all fields.
        unsafe {
            fe_os_dma_lro_config(c.as_mut_ptr());
            c.assume_init()
        }
    }

    fn enable_lro(&self) {
        let l = Self::lro_config();
        for id in 1..self.c.rx_rings {
            let ofs = id * l.ring_stride;
            self.write(l.dw1 + ofs, l.val1);
            self.write(l.dw2 + ofs, l.val2);
            self.write(l.dw3 + ofs, l.val3);
        }
        self.write(l.ctrl2, l.val_ctrl2);
        self.write(l.score, l.val_score);
        self.write(l.timer, l.val_timer);
        self.write(l.ctrl3, l.val_ctrl3);
        self.write(l.ctrl0, l.val_ctrl0);
    }

    fn disable_lro(&self) -> bool {
        let l = Self::lro_config();
        let state = self.read(l.ctrl0);
        // A hardware reset can clear a previously retained LRO operation.
        // On retry, poll an already-issued request rather than restarting it.
        if state & l.enabled != 0 && state & (l.relinquish | l.busy) == 0 {
            self.write(l.ctrl0, l.relinquish);
        }
        for _ in 0..10 {
            if self.read(l.ctrl0) & l.busy == 0 {
                for id in 1..self.c.rx_rings {
                    self.write(l.dw2 + id * l.ring_stride, 0);
                }
                self.write(l.ctrl0, 0);
                return true;
            }
            // SAFETY: called from sleepable close/reset after CPU users drained.
            unsafe { fe_os_dma_sleep() };
        }
        false
    }

    fn init(&self) -> Result<(), i32> {
        if self.c.qdma != 0 {
            self.init_fq()?;
        }
        self.init_tx()?;
        if self.c.qdma != 0 {
            self.init_rx(RxRing::Qdma)?;
        }
        self.init_rx(RxRing::Pdma(0))?;
        if self.c.hwlro != 0 {
            for id in 1..self.c.rx_rings {
                self.init_rx(RxRing::Pdma(id))?;
            }
            self.enable_lro();
        }
        if self.c.qdma != 0 {
            self.write(self.c.fc_reg, self.c.fc);
            self.write(self.c.hred_reg, 0);
        }
        Ok(())
    }

    fn free_rx(&self, ring: RxRing) {
        let (id, qdma, _, sram, _, _) = self.rx_args(ring);
        // SAFETY: DMA and all CPU users are quiescent (or were not started).
        // Presence in the zero-initialized data table is the ownership bit;
        // DMA address zero is valid, and page_pool alone owns its DMA maps.
        unsafe {
            let r = fe_os_dma_rx_ring(self.eth, id, qdma);
            let pool = fe_os_dma_pool(r);
            let count = fe_os_dma_rx_slots(r);
            for i in 0..count {
                let p = fe_os_dma_rx_take_slot(self.eth, id, qdma, i);
                if p.is_null() {
                    continue;
                }
                if pool.is_null() {
                    fe_os_dma_rx_unmap(self.eth, id, qdma, i);
                    fe_os_dma_frag_put(p);
                } else {
                    fe_os_dma_pool_put(pool, p, false);
                }
            }
            fe_os_dma_rx_destroy(self.eth, id, qdma, sram, count * self.c.rx_stride);
        }
    }

    fn free(&self) {
        let c = &self.c;
        // SAFETY: caller has confirmed hardware idle or it was never started;
        // all pollers/queues are disabled and locks are not held. A NULL
        // allocation indicates an unacquired resource during partial rollback.
        unsafe {
            for i in 0..c.netdevs {
                let dev = fe_os_dma_netdev(self.eth, i);
                if dev.is_null() {
                    continue;
                }
                for queue in 0..if c.qdma != 0 { c.tx_queues } else { 1 } {
                    fe_os_dma_reset_queue(dev, queue);
                }
            }
            // The profile is an allocation request, not the bounds of an
            // existing allocation. Release exactly the acquired slots.
            let count = fe_os_dma_tx_slots(self.eth);
            for i in 0..count {
                fe_os_dma_tx_release_slot(self.eth, i);
            }
            fe_os_dma_tx_destroy(self.eth, c.sram != 0, count * c.tx_stride);
            if c.qdma != 0 {
                fe_os_dma_fq_destroy(self.eth, c.sram != 0, c.fq_count * c.tx_stride);
                for (idx, _, n) in chunks(c.fq_count, c.fq_chunk) {
                    fe_os_dma_fq_unmap(self.eth, idx, n * c.fq_page);
                }
            }
        }
        self.free_rx(RxRing::Pdma(0));
        if c.qdma != 0 {
            self.free_rx(RxRing::Qdma);
        }
        if c.hwlro != 0 {
            for id in 1..c.rx_rings {
                self.free_rx(RxRing::Pdma(id));
            }
        }
    }
}

fn status(result: i32) -> Result<(), i32> {
    if result < 0 { Err(result) } else { Ok(()) }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_start_dma(eth: Ptr) -> i32 {
    // SAFETY: ndo_open/reset serializes power, resources and clients via RTNL.
    let d = unsafe { Device::new(eth) };
    let c = &d.c;
    let active_glo = if c.qdma != 0 { c.q_glo } else { c.p_glo };
    // SAFETY: no memory ownership changes before hardware idle is verified.
    if unsafe { fe_os_dma_wait_init(eth, active_glo) } != 0 {
        return EBUSY;
    }
    if c.qdma != 0 && unsafe { fe_os_dma_wait_init(eth, c.p_glo) } != 0 {
        return EBUSY;
    }
    if let Err(e) = d.init() {
        d.free();
        return e;
    }
    if c.qdma != 0 {
        d.write(c.q_glo, (d.read(c.q_glo) & !c.q_clr) | c.q_set);
        d.write(c.p_glo, c.p_qset);
    } else {
        d.write(c.p_glo, c.p_set);
    }
    0
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_stop_dma(eth: Ptr, reg: u32) -> bool {
    // SAFETY: serialized sleepable close. Caller retains mappings on false;
    // that does not authorize removal or DMA-domain replacement.
    unsafe { fe_os_dma_disable(eth, reg) };
    for _ in 0..10 {
        if !unsafe { fe_os_dma_busy(eth, reg) } {
            let d = unsafe { Device::new(eth) };
            if reg != d.c.p_glo || d.c.hwlro == 0 {
                return true;
            }
            // Relinquishing LRO can flush aggregated packets. Reconfirm
            // PDMA idle after that final producer has been disabled.
            return d.disable_lro() && !unsafe { fe_os_dma_busy(eth, reg) };
        }
        unsafe { fe_os_dma_sleep() };
    }
    false
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_dma_free(eth: Ptr) {
    // SAFETY: caller confirmed idle with mtk_stop_dma (all enabled engines).
    unsafe { Device::new(eth) }.free();
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_page_pool_enabled(eth: Ptr) -> bool {
    // SAFETY: valid FE and static SoC profile; helper does not mutate FE.
    unsafe { fe_os_dma_has_pool(eth) }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_max_lro_buf_alloc(gfp: u32) -> Ptr {
    // SAFETY: ownership of the returned page fragment is transferred to caller.
    unsafe { fe_os_dma_lro_frag(gfp) }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_page_pool_get_buff(pool: Ptr, addr: Ptr, gfp: u32) -> Ptr {
    // SAFETY: pool live and allocation serialized by caller; addr points
    // to aligned writable dma_addr_t.
    unsafe { fe_os_dma_pool_get(pool, addr, gfp) }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_rx_put_buff(ring: Ptr, p: Ptr, napi: bool) {
    // SAFETY: caller exclusively owns the fragment from this live ring.
    unsafe {
        let pool = fe_os_dma_pool(ring);
        if pool.is_null() {
            fe_os_dma_frag_put(p);
        } else {
            fe_os_dma_pool_put(pool, p, napi);
        }
    }
}

unsafe extern "C" {
    fn fe_os_dma_has_pool(eth: Ptr) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_bases_must_fit_even_with_36_bit_streaming_dma() {
        assert_eq!(ring_addr(0, 0), Ok(0));
        assert_eq!(ring_addr(0xffff_ff80, 127), Ok(0xffff_ff80));
        assert_eq!(ring_addr(0xffff_ff80, 128), Err(EOVERFLOW));
        assert_eq!(ring_addr(1 << 32, 0), Err(EOVERFLOW));
        assert_eq!(ring_addr(u64::MAX, 1), Err(EOVERFLOW));
    }

    #[test]
    fn exact_map_and_free_lengths_including_short_final_chunk() {
        for chunk in [1, 16, 512, 2048] {
            for count in [0, chunk - 1, chunk, chunk + 1, chunk * 2 + 5, 65_535] {
                let mut next = 0;
                for (index, start, len) in chunks(count, chunk) {
                    assert_eq!(start, next);
                    assert_eq!(index * chunk, start);
                    assert!(len > 0 && len <= chunk);
                    next += len;
                }
                assert_eq!(next, count);
            }
        }
    }
}
