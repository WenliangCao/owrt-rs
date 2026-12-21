// SPDX-License-Identifier: GPL-2.0-only
//! WED buffer manager and ring ownership. WPDMA rings are redirected through
//! a pair of WED-owned allocations. TX-free events instead borrow mt76's ring.

mod platform;

use crate::{Device, field, regs::*};
use core::ffi::c_void;
use platform::{Pending, Queue, Slot, Window};

const EINVAL: i32 = -22;
const TX_BYTES: u32 = 2048;
pub(crate) const RRO_BYTES: u32 = 128;
const WDMA_RING_SIZE: u32 = 1024;
const RRO_QUEUE_SIZE: u32 = 8192;
const BM_SLOTS: u32 = 65536;
// TX BM reserves one group per 256 ring entries on v1/v2. The maximum
// hardware payload must fit after the wireless header in each 2 KiB slice.
pub(crate) const TX_GROUP: u32 = 128;
pub(crate) const RESERVED_GROUPS: u32 = TX_RING_SIZE / 256;
pub(crate) const TX_PACKET_BYTES: u32 = 1920;

pub(crate) const AMSDU_NPAGES: u32 = 32;
pub(crate) const RX_PG_BM_CNT: u32 = 8192;
pub(crate) const TX_RING_SIZE: u32 = 2048;
pub(crate) const TX_BM_PKT_CNT: u32 = 32768;
pub(crate) const MIOD_BYTES: u32 = 16 * 128;
pub(crate) const FB_CMD_CNT: u32 = 1024;

fn tx_control(version: u32, head: u32) -> Result<u32, i32> {
    if !(1..=TX_BYTES - TX_PACKET_BYTES).contains(&head) {
        return Err(EINVAL);
    }
    let payload = TX_BYTES - head;
    let tail = if version == 1 {
        MTK_WDMA_DESC_CTRL_LAST_SEG1 | field(MTK_WDMA_DESC_CTRL_LEN1, payload)
    } else {
        MTK_WDMA_DESC_CTRL_LAST_SEG0 | field(MTK_WDMA_DESC_CTRL_LEN1_V2, payload)
    };
    Ok(field(MTK_WDMA_DESC_CTRL_LEN0, head) | tail)
}

pub(crate) fn tx_buffer_alloc(d: &Device<'_>) -> Result<(), i32> {
    let c = platform::config(d);
    let max_groups = if d.version() >= 3 {
        MTK_WED_TX_TKID_CTRL_VLD_GRP_NUM_V3
    } else {
        MTK_WED_TX_BM_CTRL_VLD_GRP_NUM
    };
    if c.nbuf == 0
        || (d.version() < 3 && c.nbuf < RESERVED_GROUPS * TX_GROUP)
        || !c.nbuf.is_multiple_of(TX_GROUP)
        || c.nbuf > max_groups * TX_GROUP
        || c.token_start > BM_SLOTS - c.nbuf
    {
        return Err(EINVAL);
    }
    let count = if d.version() >= 3 { BM_SLOTS } else { c.nbuf };
    let mut buffers = Pending::allocate(d, Slot::TxBuffer, count)?;
    buffers.map_pages(c.token_start)?;
    buffers.publish()
}

pub(crate) fn free_tx_buffer(d: &Device<'_>) {
    Slot::TxBuffer.release(d)
}

pub(crate) fn amsdu_buffer_alloc(d: &Device<'_>) -> Result<(), i32> {
    if d.version() < 3 {
        return Ok(());
    }
    let mut segments = Pending::allocate(d, Slot::Amsdu, AMSDU_NPAGES)?;
    segments.map_pages(0)?;
    segments.publish()
}

pub(crate) fn amsdu_free_buffer(d: &Device<'_>) {
    Slot::Amsdu.release(d)
}

pub(crate) fn rro_alloc(d: &Device<'_>) -> Result<(), i32> {
    let (start, bytes) = platform::dlm(d)?;
    let min_bytes = u64::from(MIOD_BYTES + FB_CMD_CNT * 4);
    if bytes < min_bytes || start > (1u64 << 32) - min_bytes || start & 3 != 0 {
        return Err(EINVAL);
    }
    let ring = Pending::allocate(d, Slot::Rro, RRO_QUEUE_SIZE)?;
    platform::set_dlm(d, start as u32, start as u32 + MIOD_BYTES);
    ring.publish()
}

pub(crate) fn rx_buffer_alloc(d: &Device<'_>) -> Result<(), i32> {
    if Slot::RxBuffer.address(d).is_some() {
        // Plain stop/start preserves the live pool. SER releases it explicitly.
        return Ok(());
    }
    let c = platform::config(d);
    // RX_BM_SW_TAIL counts posted packets. The 16-bit hardware producer index
    // may still address every descriptor, even on reduced-token images.
    if c.rx_nbuf != BM_SLOTS
        || !(1..=MTK_WED_RX_BM_SW_TAIL).contains(&c.rx_npkt)
        || !(1..=MTK_WED_RX_BM_RX_DMAD_SDL0).contains(&c.rx_size)
    {
        return Err(EINVAL);
    }
    Pending::allocate(d, Slot::RxBuffer, c.rx_nbuf)?.publish()?;
    if let Err(err) = platform::init_rx(d, c.rx_npkt) {
        // This BM has not reached hardware. Only its descriptors are
        // ours. mt7915 keeps the partial fill with live queue tokens
        // until both engines stop, then drains the shared IDR.
        Slot::RxBuffer.release(d);
        return Err(err);
    }
    if d.hw_rro() {
        let result = Pending::allocate(d, Slot::RroPages, c.rx_nbuf).and_then(|mut pages| {
            pages.map_pages(0)?;
            pages.publish()
        });
        if result.is_err() {
            platform::release_rx(d);
        }
        return result;
    }
    Ok(())
}

pub(crate) fn free_rx_buffer(d: &Device<'_>) {
    platform::release_rx(d);
    Slot::RroPages.release(d);
}

pub(crate) fn free_tx_rings(d: &Device<'_>) {
    for q in Queue::ALL {
        Slot::Tx(q).release(d);
        Slot::WdmaRx(q).release(d);
    }
}

pub(crate) fn free_rx_rings(d: &Device<'_>) {
    free_rx_buffer(d);
    Slot::Rro.release(d);
    for q in Queue::ALL {
        Slot::Rx(q).release(d);
        Slot::WdmaTx(q).release(d);
    }
}

pub(crate) fn reset_tx_rings(d: &Device<'_>) {
    for q in Queue::ALL {
        Slot::Tx(q).reset(d, false);
    }
}

pub(crate) fn reset_rx_rings(d: &Device<'_>) {
    for q in Queue::ALL {
        Slot::Rx(q).reset(d, false);
    }
}

pub(crate) fn has_rx_wdma(d: &Device<'_>, idx: u32) -> bool {
    Queue::new(idx).is_ok_and(|q| Slot::WdmaRx(q).address(d).is_some())
}

fn prepare<'d>(
    d: &'d Device<'d>,
    slot: Slot,
    count: u32,
    reset: bool,
) -> Result<Option<Pending<'d>>, i32> {
    if slot.allocated(d, count)? {
        return Ok(None);
    }
    if reset {
        return Err(EINVAL);
    }
    let ring = Pending::allocate(d, slot, count)?;
    ring.reset();
    Ok(Some(ring))
}

/// Publish neither ring until both allocations have succeeded. Failed pairs
/// leave prior registers and any idle WDMA allocation untouched.
fn pair(
    d: &Device<'_>,
    ring: Slot,
    wdma: Slot,
    count: u32,
    reset: bool,
) -> Result<(u32, u32), i32> {
    let a = prepare(d, ring, count, reset)?;
    let b = prepare(d, wdma, WDMA_RING_SIZE, reset)?;
    if let Some(a) = a {
        a.publish()?;
    }
    if let Some(b) = b {
        b.publish()?;
    }
    Ok((
        ring.address(d).ok_or(EINVAL)?,
        wdma.address(d).ok_or(EINVAL)?,
    ))
}

fn wdma_rx(d: &Device<'_>, i: u32, bus: u32, count: u32) {
    let target = MTK_WDMA_RING_RX(i);
    d.wdma_write(target + MTK_WED_RING_OFS_BASE, bus);
    d.wdma_write(target + MTK_WED_RING_OFS_COUNT, count);
    d.wdma_write(target + MTK_WED_RING_OFS_CPU_IDX, 0);
    d.write(MTK_WED_WDMA_RING_RX(i) + MTK_WED_RING_OFS_BASE, bus);
    d.write(MTK_WED_WDMA_RING_RX(i) + MTK_WED_RING_OFS_COUNT, count);
}

pub(crate) fn ensure_wdma_rx(d: &Device<'_>) -> Result<(), i32> {
    for q in Queue::ALL {
        let slot = Slot::WdmaRx(q);
        if let Some(ring) = prepare(d, slot, WDMA_RING_SIZE, false)? {
            // The hardware starts at 16 entries. Keep full backing so a later
            // WLAN queue can use the same address without a live DMA free.
            ring.publish()?;
            wdma_rx(d, q.index(), slot.address(d).ok_or(EINVAL)?, 16);
        }
    }
    let q = Queue::ALL[0];
    if WDMA_RING_FIXES_25127 && d.version() == 2 && Slot::Rx(q).address(d).is_none() {
        // On a single-band attachment WLAN may supply only RX1. WED v2
        // still needs TX WDMA0, even though no matching WLAN RX0 exists.
        let slot = Slot::WdmaTx(q);
        let reset = slot.address(d).is_some();
        if let Some(ring) = prepare(d, slot, WDMA_RING_SIZE, reset)? {
            ring.publish()?;
        }
        wdma_tx(d, q, slot.address(d).ok_or(EINVAL)?, reset);
    }
    Ok(())
}

fn wdma_tx(d: &Device<'_>, q: Queue, bus: u32, reset: bool) {
    let i = q.index();
    let slot = Slot::WdmaTx(q);
    if d.version() >= 3 {
        slot.reset(d, true);
    }
    let target = MTK_WDMA_RING_TX(i);
    d.wdma_write(target + MTK_WED_RING_OFS_BASE, bus);
    d.wdma_write(target + MTK_WED_RING_OFS_COUNT, WDMA_RING_SIZE);
    d.wdma_write(target + MTK_WED_RING_OFS_CPU_IDX, 0);
    d.wdma_write(target + MTK_WED_RING_OFS_DMA_IDX, 0);
    // .7 leaves both halves of a v3 descriptor in their paired reset state.
    if reset && (!WDMA_RING_FIXES_25127 || d.version() < 3) {
        slot.reset(d, false);
    }
    if i == 0 {
        d.write(MTK_WED_WDMA_RING_TX + MTK_WED_RING_OFS_BASE, bus);
        d.write(
            MTK_WED_WDMA_RING_TX + MTK_WED_RING_OFS_COUNT,
            WDMA_RING_SIZE,
        );
        d.write(MTK_WED_WDMA_RING_TX + MTK_WED_RING_OFS_CPU_IDX, 0);
        d.write(MTK_WED_WDMA_RING_TX + MTK_WED_RING_OFS_DMA_IDX, 0);
    }
}

/// # Safety
/// `regs` covers the live WLAN queue MMIO registers until detach. The caller
/// has serialized queue setup and stopped the queue before a reset.
pub(crate) unsafe fn tx_ring_setup(
    d: &Device<'_>,
    idx: u32,
    regs: *mut c_void,
    reset: bool,
) -> Result<(), i32> {
    let q = Queue::new(idx)?;
    // SAFETY: supplied by the WLAN driver under the requirements above.
    let window = unsafe { Window::new(d, regs) }?;
    let ring = Slot::Tx(q);
    let (bus, wdma) = pair(d, ring, Slot::WdmaRx(q), TX_RING_SIZE, reset)?;
    wdma_rx(d, idx, wdma, WDMA_RING_SIZE);
    window.bind(Some(ring), MTK_WED_RING_TX(idx))?;
    if d.version() >= 3 && idx == 1 {
        let clear = MTK_WED_WDMA_RX_PREF_RX0_SIDX_CLR | MTK_WED_WDMA_RX_PREF_RX1_SIDX_CLR;
        d.set(MTK_WED_WDMA_RX_PREF_CFG, clear);
        d.clear(MTK_WED_WDMA_RX_PREF_CFG, clear);
        d.write(
            MTK_WED_WDMA_RX_PREF_FIFO_CFG,
            MTK_WED_WDMA_RX_PREF_FIFO_RX0_CLR | MTK_WED_WDMA_RX_PREF_FIFO_RX1_CLR,
        );
        d.write(MTK_WED_WDMA_RX_PREF_FIFO_CFG, 0);
    }
    window.write(MTK_WED_RING_OFS_BASE, bus);
    window.write(MTK_WED_RING_OFS_COUNT, TX_RING_SIZE);
    window.write(MTK_WED_RING_OFS_CPU_IDX, 0);
    let mirror = MTK_WED_WPDMA_RING_TX(idx);
    d.write(mirror + MTK_WED_RING_OFS_BASE, bus);
    d.write(mirror + MTK_WED_RING_OFS_COUNT, TX_RING_SIZE);
    d.write(mirror + MTK_WED_RING_OFS_CPU_IDX, 0);
    Ok(())
}

/// # Safety
/// Same conditions as [`tx_ring_setup`], for a WLAN receive ring.
pub(crate) unsafe fn rx_ring_setup(
    d: &Device<'_>,
    idx: u32,
    regs: *mut c_void,
    reset: bool,
) -> Result<(), i32> {
    let q = Queue::new(idx)?;
    // SAFETY: supplied by the WLAN driver under the requirements above.
    let window = unsafe { Window::new(d, regs) }?;
    let count = d.rx_ring_size();
    let ring = Slot::Rx(q);
    let (bus, wdma) = pair(d, ring, Slot::WdmaTx(q), count, reset)?;
    wdma_tx(d, q, wdma, reset);
    window.bind(Some(ring), MTK_WED_RING_RX_DATA(idx))?;
    window.write(MTK_WED_RING_OFS_BASE, bus);
    window.write(MTK_WED_RING_OFS_COUNT, count);
    let mirror = MTK_WED_WPDMA_RING_RX_DATA(idx);
    d.write(mirror + MTK_WED_RING_OFS_BASE, bus);
    d.write(mirror + MTK_WED_RING_OFS_COUNT, count);
    Ok(())
}

/// # Safety
/// `regs` points to the initialized TX-free queue shared with mt76. The
/// caller pins the ring and its register window through WED detach.
pub(crate) unsafe fn txfree_ring_setup(d: &Device<'_>, regs: *mut c_void) -> Result<(), i32> {
    // SAFETY: supplied by the WLAN driver under the requirements above.
    let window = unsafe { Window::new(d, regs) }?;
    let idx = u32::from(d.version() == 1);
    window.bind(None, MTK_WED_RING_RX(idx))?;
    for offset in [
        MTK_WED_RING_OFS_BASE,
        MTK_WED_RING_OFS_COUNT,
        MTK_WED_RING_OFS_CPU_IDX,
    ] {
        let value = window.read(offset);
        d.write(MTK_WED_RING_RX(idx) + offset, value);
        d.write(MTK_WED_WPDMA_RING_RX(idx) + offset, value);
    }
    Ok(())
}
