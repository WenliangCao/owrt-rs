// SPDX-License-Identifier: GPL-2.0-only
//! Linux-side ownership of DMA allocations. The mt76 caller serializes setup,
//! reset and removal. WED and IRQ handlers never modify the allocation records.
//! No Rust reference into a device, a live descriptor or an MMIO window escapes.

use super::{AMSDU_NPAGES, EINVAL, RRO_BYTES, RX_PG_BM_CNT, TX_BM_PKT_CNT, TX_BYTES};
use crate::{Device, regs::*};
use core::{ffi::c_void, mem, num::NonZeroU32};

const ENOMEM: i32 = -12;
const EBUSY: i32 = -16;
const ERANGE: i32 = -34;

// Discriminants and record layout are shared with bridge.c and bridge.h.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    TxBuf,
    RxBuf,
    RroBuf,
    Amsdu,
    Rro,
    Tx,
    Rx,
    WdmaRx,
    WdmaTx,
    TxFree,
}

#[repr(C)]
#[derive(Default)]
pub(super) struct Config {
    pub nbuf: u32,
    pub token_start: u32,
    pub rx_nbuf: u32,
    pub rx_npkt: u32,
    pub rx_size: u32,
}

#[repr(C)]
#[derive(Default)]
struct Region {
    cpu: *mut u32,
    bus: u64,
    pages: *mut c_void,
    count: u32,
    stride: u32,
}
const _: () = assert!(size_of::<Region>() == 32);

unsafe extern "C" {
    fn wed_dma_config(dev: *mut c_void, out: *mut Config);
    fn wed_dma_slot(dev: *mut c_void, slot: Kind, i: u32, region: *mut Region, store: bool);
    fn wed_dma_bind(dev: *mut c_void, slot: Kind, i: u32, base: u32, regs: *mut c_void);
    fn wed_dma_read(regs: *mut c_void, offset: u32) -> u32;
    fn wed_dma_write(regs: *mut c_void, offset: u32, value: u32);
    fn wed_dma_page_size() -> NonZeroU32;
    fn wed_dma_coherent(dev: *mut c_void, region: *mut Region) -> i32;
    fn wed_dma_release_coherent(dev: *mut c_void, region: *mut Region);
    fn wed_dma_segments(count: u32) -> *mut c_void;
    fn wed_dma_segments_free(table: *mut c_void);
    fn wed_dma_map_segment(dev: *mut c_void, table: *mut c_void, i: u32, addr: *mut u64) -> i32;
    fn wed_dma_unmap_segment(dev: *mut c_void, table: *mut c_void, i: u32);
    fn wed_dma_push(dev: *mut c_void, first: *mut *mut c_void, addr: *mut u64) -> i32;
    fn wed_dma_pop(dev: *mut c_void, first: *mut *mut c_void);
    fn wed_dma_sync(dev: *mut c_void, addr: u64);
    fn wed_dma_init_tx(dev: *mut c_void, page: *mut c_void, offset: u32, token: u32) -> u32;
    fn wed_dma_init_rx(dev: *mut c_void, size: u32) -> i32;
    fn wed_dma_release_rx(dev: *mut c_void);
    fn wed_dma_dlm(dev: *mut c_void, start: *mut u64, bytes: *mut u64) -> i32;
    fn wed_dma_set_dlm(dev: *mut c_void, miod: u32, feedback: u32);
}

pub(super) fn config(d: &Device<'_>) -> Config {
    let mut c = Config::default();
    // SAFETY: Device pins the callback data. C fills a private scalar copy.
    unsafe { wed_dma_config(d.raw(), &mut c) };
    c
}

fn status(result: i32) -> Result<(), i32> {
    match result {
        0 => Ok(()),
        n if n < 0 => Err(n),
        _ => Err(EINVAL),
    }
}

pub(super) fn dlm(d: &Device<'_>) -> Result<(u64, u64), i32> {
    let (mut start, mut len) = (0, 0);
    // SAFETY: the WED node remains referenced. The outputs are two distinct u64s.
    status(unsafe { wed_dma_dlm(d.raw(), &mut start, &mut len) })?;
    Ok((start, len))
}

pub(super) fn set_dlm(d: &Device<'_>, miod: u32, feedback: u32) {
    // SAFETY: the RRO fields are written only during attach.
    unsafe { wed_dma_set_dlm(d.raw(), miod, feedback) }
}

fn page_size() -> NonZeroU32 {
    // SAFETY: compile-time PAGE_SIZE between 4 and 64 KiB.
    unsafe { wed_dma_page_size() }
}

#[derive(Clone, Copy)]
pub(super) struct Queue(u32);
impl Queue {
    pub const ALL: [Self; 2] = [Self(0), Self(1)];

    pub fn new(idx: u32) -> Result<Self, i32> {
        if idx < 2 { Ok(Self(idx)) } else { Err(EINVAL) }
    }

    pub fn index(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy)]
pub(super) enum Slot {
    TxBuffer,
    RxBuffer,
    RroPages,
    Amsdu,
    Rro,
    Tx(Queue),
    Rx(Queue),
    WdmaRx(Queue),
    WdmaTx(Queue),
}

impl Slot {
    fn key(self) -> (Kind, u32) {
        match self {
            Self::TxBuffer => (Kind::TxBuf, 0),
            Self::RxBuffer => (Kind::RxBuf, 0),
            Self::RroPages => (Kind::RroBuf, 0),
            Self::Amsdu => (Kind::Amsdu, 0),
            Self::Rro => (Kind::Rro, 0),
            Self::Tx(q) => (Kind::Tx, q.index()),
            Self::Rx(q) => (Kind::Rx, q.index()),
            Self::WdmaRx(q) => (Kind::WdmaRx, q.index()),
            Self::WdmaTx(q) => (Kind::WdmaTx, q.index()),
        }
    }

    fn stride(self, d: &Device<'_>) -> u32 {
        match self {
            Self::TxBuffer if d.version() >= 3 => 8,
            Self::RxBuffer | Self::RroPages => 8,
            Self::WdmaRx(_) | Self::WdmaTx(_) if d.version() >= 2 => 32,
            Self::Amsdu => 0,
            _ => 16,
        }
    }

    fn page_count(self, d: &Device<'_>, count: u32) -> u32 {
        match self {
            // v3 has twice as many descriptors as initially posted packets.
            Self::TxBuffer if d.version() >= 3 => TX_BM_PKT_CNT * TX_BYTES / page_size(),
            Self::TxBuffer => count * TX_BYTES / page_size(),
            Self::RroPages => RX_PG_BM_CNT * RRO_BYTES / page_size(),
            Self::Amsdu => AMSDU_NPAGES,
            _ => 0,
        }
    }

    fn load(self, d: &Device<'_>) -> Region {
        let (kind, idx) = self.key();
        let mut area = Region::default();
        // SAFETY: idx is a checked queue number. C writes only our local Region.
        unsafe { wed_dma_slot(d.raw(), kind, idx, &mut area, false) };
        area
    }

    fn store(self, d: &Device<'_>, area: &mut Region) {
        let (kind, idx) = self.key();
        // SAFETY: only fully initialized owners and empty records are stored.
        unsafe { wed_dma_slot(d.raw(), kind, idx, area, true) };
    }

    pub fn address(self, d: &Device<'_>) -> Option<u32> {
        let r = self.load(d);
        (!r.cpu.is_null()).then_some(r.bus as u32)
    }

    pub fn allocated(self, d: &Device<'_>, count: u32) -> Result<bool, i32> {
        let r = self.load(d);
        if r.cpu.is_null() {
            return Ok(false);
        }
        // Never program a new COUNT against a reused, smaller allocation.
        if r.count != count || r.stride != self.stride(d) {
            return Err(EINVAL);
        }
        Ok(true)
    }

    pub fn release(self, d: &Device<'_>) {
        let area = self.load(d);
        if area.cpu.is_null() && area.pages.is_null() {
            return;
        }
        self.store(d, &mut Region::default());
        let mapped = self.page_count(d, area.count);
        // Taking the record transfers the entire initialized prefix back to Drop.
        drop(Pending {
            d,
            slot: self,
            area,
            mapped,
        });
    }

    pub fn reset(self, d: &Device<'_>, pair: bool) {
        let area = self.load(d);
        if !area.cpu.is_null() {
            area.reset(self, pair);
        }
    }
}

impl Region {
    fn reset(&self, slot: Slot, pair: bool) {
        if self.stride < 16 || self.cpu.is_null() {
            return;
        }
        let control = if matches!(slot, Slot::Rx(_)) {
            MTK_WFDMA_DESC_CTRL_TO_HOST
        } else {
            MTK_WDMA_DESC_CTRL_DMA_DONE
        };
        for i in 0..self.count {
            let first = (i * self.stride / 4) as usize;
            let mut info = 0;
            if pair && self.stride == 32 {
                info = MTK_WDMA_TXD0_DESC_INFO_DMA_DONE;
                // SAFETY: each v3 WDMA TX pair has two 16-byte halves. No CPU
                // reference is created and the hardware indices are reset separately.
                unsafe {
                    self.cpu.add(first + 4).cast::<[u32; 4]>().write_volatile([
                        0,
                        control.to_le(),
                        0,
                        MTK_WDMA_TXD1_DESC_INFO_DMA_DONE.to_le(),
                    ])
                };
            }
            // SAFETY: the coherent allocation is count * stride bytes with
            // >=4-byte alignment. Preserve the unused tail for regular reset.
            unsafe {
                self.cpu.add(first).cast::<[u32; 4]>().write_volatile([
                    0,
                    control.to_le(),
                    0,
                    info.to_le(),
                ])
            };
        }
    }
}

/// An unpublished allocation. The successful map count is independent of the
/// buffer count, so a failed allocation never unmaps an uninitialized address.
pub(super) struct Pending<'d> {
    d: &'d Device<'d>,
    slot: Slot,
    area: Region,
    mapped: u32,
}

impl<'d> Pending<'d> {
    pub fn allocate(d: &'d Device<'d>, slot: Slot, count: u32) -> Result<Self, i32> {
        let old = slot.load(d);
        if !old.cpu.is_null() || !old.pages.is_null() {
            return Err(EBUSY);
        }
        if count == 0 || count > 65536 {
            return Err(EINVAL);
        }
        let stride = slot.stride(d);
        if old.stride != 0 && old.stride != stride {
            return Err(EINVAL);
        }
        let mut a = Self {
            d,
            slot,
            area: Region {
                count,
                stride,
                ..Region::default()
            },
            mapped: 0,
        };
        if matches!(slot, Slot::Amsdu) {
            // SAFETY: kcalloc returns a zeroed array of AMSDU_NPAGES entries.
            a.area.pages = unsafe { wed_dma_segments(AMSDU_NPAGES) };
            if a.area.pages.is_null() {
                return Err(ENOMEM);
            }
        }
        if stride != 0 {
            // SAFETY: size is 1..65536 times 8, 16 or 32. On success both
            // pointers stay owned by this value until publish or Drop.
            status(unsafe { wed_dma_coherent(d.raw(), &mut a.area) })?;
            if a.area.bus > (1u64 << 32) - u64::from(count * stride) {
                return Err(ERANGE);
            }
        }
        Ok(a)
    }

    pub fn reset(&self) {
        self.area.reset(self.slot, false)
    }

    pub fn publish(mut self) -> Result<(), i32> {
        if self.mapped != self.slot.page_count(self.d, self.area.count) {
            return Err(EINVAL);
        }
        self.slot.store(self.d, &mut self.area);
        mem::forget(self);
        Ok(())
    }

    pub fn map_pages(&mut self, token: u32) -> Result<(), i32> {
        let amsdu = matches!(self.slot, Slot::Amsdu);
        let pages = self.slot.page_count(self.d, self.area.count);
        let size = page_size().get();
        while self.mapped < pages {
            let i = self.mapped;
            let mut bus = 0;
            if amsdu {
                // SAFETY: i is the next vacant element in the A-MSDU table.
                status(unsafe { wed_dma_map_segment(self.d.raw(), self.area.pages, i, &mut bus) })?;
            } else {
                // SAFETY: the private list is empty or owns i mapped pages. C
                // links a new page only after a successful bidirectional map.
                status(unsafe { wed_dma_push(self.d.raw(), &mut self.area.pages, &mut bus) })?;
            }
            self.mapped += 1;
            let bytes = if amsdu { size << 4 } else { size };
            if bus > (1u64 << 32) - u64::from(bytes) {
                return Err(ERANGE);
            }
            if amsdu {
                continue;
            }
            self.fill_page(i, bus as u32, token, size)?;
            // SAFETY: successful page map above, same device and direction.
            unsafe { wed_dma_sync(self.d.raw(), bus) };
        }
        Ok(())
    }

    fn fill_page(&self, i: u32, bus: u32, token: u32, size: u32) -> Result<(), i32> {
        let rx = matches!(self.slot, Slot::RroPages);
        let len = if rx { RRO_BYTES } else { TX_BYTES };
        for n in 0..size / len {
            let index = i * (size / len) + n;
            if index >= self.area.count {
                return Err(EINVAL);
            }
            let offset = n * len;
            let addr = bus + offset;
            // SAFETY: the coherent array was allocated for `count` descriptors
            // of the selected stride. The unpublished page is CPU-owned.
            let p = unsafe { self.area.cpu.add((index * self.area.stride / 4) as usize) };
            if self.area.stride == 8 {
                // WED's 32-bit coherent and streaming masks leave SDP_H zero.
                let ctrl = if rx { 0 } else { token << 16 };
                // SAFETY: exactly one pair of little-endian words fits here.
                unsafe { p.cast::<[u32; 2]>().write([addr.to_le(), ctrl.to_le()]) };
            } else {
                // SAFETY: the v1/v2 init_buf callback writes at most TX_BYTES
                // into this mapped page and cannot retain the CPU pointer.
                let head = unsafe {
                    wed_dma_init_tx(self.d.raw(), self.area.pages, offset, token + index)
                };
                let ctrl = super::tx_control(self.d.version(), head)?;
                // SAFETY: the remaining TX format is 16 bytes. tx_control
                // rejects a header that would point outside the page.
                unsafe {
                    p.cast::<[u32; 4]>().write([
                        addr.to_le(),
                        ctrl.to_le(),
                        (addr + head).to_le(),
                        0,
                    ])
                };
            }
        }
        Ok(())
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let amsdu = matches!(self.slot, Slot::Amsdu);
        while self.mapped > 0 {
            self.mapped -= 1;
            if amsdu {
                // SAFETY: only the successfully initialized prefix is unmapped.
                unsafe { wed_dma_unmap_segment(self.d.raw(), self.area.pages, self.mapped) };
            } else {
                // SAFETY: each successful push has an exclusive matching pop.
                // No address is inferred from a hardware-visible descriptor.
                unsafe { wed_dma_pop(self.d.raw(), &mut self.area.pages) };
            }
        }
        if !self.area.cpu.is_null() {
            // SAFETY: same DMA device, address and byte count as allocation.
            unsafe { wed_dma_release_coherent(self.d.raw(), &mut self.area) };
        }
        if amsdu && !self.area.pages.is_null() {
            // SAFETY: all entries are gone and this is the last owner.
            unsafe { wed_dma_segments_free(self.area.pages) };
        }
    }
}

pub(super) fn init_rx(d: &Device<'_>, count: u32) -> Result<(), i32> {
    let region = Slot::RxBuffer.load(d);
    if region.cpu.is_null() || count > region.count {
        return Err(EINVAL);
    }
    // SAFETY: mt76 owns the RX token IDR and has an array with `count` free
    // records. mt76 retains responsibility for partial fills on failure.
    status(unsafe { wed_dma_init_rx(d.raw(), count) })
}

pub(super) fn release_rx(d: &Device<'_>) {
    if Slot::RxBuffer.address(d).is_some() {
        // SAFETY: called once after successful mt76 initialization and after
        // the caller stopped RX DMA or before it could be enabled.
        unsafe { wed_dma_release_rx(d.raw()) };
        Slot::RxBuffer.release(d);
    }
}

/// MMIO window of a queue borrowed from mt76. The hardware uses offsets
/// 0, 4 and 8 for BASE, COUNT and CPU_IDX in the first twelve bytes.
pub(super) struct Window<'d> {
    dev: &'d Device<'d>,
    regs: *mut c_void,
}
impl<'d> Window<'d> {
    /// # Safety
    /// mt76 owns this live window through WED detach.
    pub unsafe fn new(dev: &'d Device<'d>, regs: *mut c_void) -> Result<Self, i32> {
        if regs.is_null() {
            Err(EINVAL)
        } else {
            Ok(Self { dev, regs })
        }
    }

    pub fn bind(&self, slot: Option<Slot>, base: u32) -> Result<(), i32> {
        let (kind, idx) = match slot {
            None => (Kind::TxFree, 0),
            Some(r @ (Slot::Tx(_) | Slot::Rx(_))) => r.key(),
            _ => return Err(EINVAL),
        };
        // SAFETY: only checked queues or the single shared TX free ring.
        unsafe { wed_dma_bind(self.dev.raw(), kind, idx, base, self.regs) };
        Ok(())
    }

    pub fn read(&self, offset: u32) -> u32 {
        if !matches!(offset, 0 | 4 | 8) {
            return 0;
        }
        // SAFETY: aligned read in the caller-owned window.
        unsafe { wed_dma_read(self.regs, offset) }
    }

    pub fn write(&self, offset: u32, value: u32) {
        if !matches!(offset, 0 | 4 | 8) {
            return;
        }
        // SAFETY: aligned write in the caller-owned window.
        unsafe { wed_dma_write(self.regs, offset, value) }
    }
}
