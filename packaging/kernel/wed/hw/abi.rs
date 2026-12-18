// SPDX-License-Identifier: GPL-2.0-only
//! Kernel-owned fields and WPDMA windows. Never borrow the C device or the
//! register bank as a Rust struct, even transiently during setup.

use crate::{Device, dma, regs::*};
use core::{ffi::c_void, marker::PhantomData, ptr::NonNull};

type Raw = *mut c_void;

macro_rules! scalar_fields {
    ($($name:ident),+ $(,)?) => {$(
        pub(super) fn $name(&self) -> u32 {
            unsafe extern "C" {
                #[link_name = concat!("wed_rs_hw_", stringify!($name))]
                fn read(dev: Raw) -> u32;
            }
            // SAFETY: The device, WLAN configuration and SoC table live through
            // the callback. The bridge copies a single scalar, never a pointer.
            unsafe { read(self.raw()) }
        }
    )+};
}

unsafe extern "C" {
    fn wed_rs_hw_write_reset(dev: Raw, mask: u32) -> i32;
    fn wed_rs_hw_read_reset(dev: Raw, value: *mut u32) -> i32;
    fn wed_rs_hw_enable_pcie(dev: Raw, mask: u32) -> bool;
    fn wed_rs_hw_element(dev: Raw, idx: u8) -> u64;
    fn wed_rs_hw_amsdu(dev: Raw, idx: u32, addr: *mut u32) -> bool;
    fn wed_rs_hw_irq_error(dev: Raw, status: u32);
    fn wed_rs_hw_timeout(dev: Raw, kind: u32, idx: u32);
    fn wed_rs_hw_ring(dev: Raw, kind: u32, idx: u32) -> Raw;
    fn wed_rs_hw_bind(ring: Raw, regs: Raw);
    fn wed_rs_hw_publish(ring: Raw);
    fn wed_rs_hw_configured(ring: Raw) -> bool;
    fn wed_rs_hw_wpdma_read(ring: Raw, offset: u32) -> u32;
}

impl Device<'_> {
    // A failed access cannot establish ownership of an in-flight queue.
    pub(crate) fn write_reset(&self, mask: u32) -> Result<(), i32> {
        // SAFETY: The callback pins the regmap. The offset is fixed in C.
        match unsafe { wed_rs_hw_write_reset(self.raw(), mask) } {
            0 => Ok(()),
            err => Err(err),
        }
    }

    pub(super) fn read_reset(&self) -> Result<u32, i32> {
        let mut value = 0;
        // SAFETY: The regmap writes a single u32 and does not keep its address.
        match unsafe { wed_rs_hw_read_reset(self.raw(), &mut value) } {
            0 => Ok(value),
            err => Err(err),
        }
    }

    scalar_fields!(
        wdma_base,
        pcie_base,
        tx_bm_reg,
        rx_reg0,
        rx_reg1,
        tx_bm_addr,
        tx_bm_size,
        rx_bm_addr,
        pg_bm_addr,
        miod_addr,
        fdbk_addr,
        rroq_addr,
        device_id,
        msi,
        wcid_512,
        token_start,
        nbuf,
        rx_npkt,
        rx_size,
        phy_base,
        wpdma_phys,
        wpdma_int,
        wpdma_mask,
        wpdma_tx,
        wpdma_txfree,
        wpdma_rx_glo,
        wpdma_rx0,
        wpdma_rx1,
        wpdma_rro0,
        wpdma_rro1,
        wpdma_rx_pg,
        tx_irq0,
        tx_irq1,
        txfree_irq,
        rx_irq0,
        rx_irq1,
        rro_irq0,
        rro_irq1,
        pg_irq0,
        pg_irq1,
        pg_irq2,
        amsdu_max_len,
        amsdu_max_subframes,
        ack_sn_addr,
        window_size,
        particular_sid,
        particular_addr,
        session_groups,
    );

    pub(super) fn enable_pcie(&self) -> bool {
        // SAFETY: The Ethernet platform device outlives its WED attachment.
        unsafe { wed_rs_hw_enable_pcie(self.raw(), 1) }
    }

    pub(super) fn address_element(&self, idx: u8) -> u64 {
        // SAFETY: The bridge statically checks the array spans all u8 indices.
        unsafe { wed_rs_hw_element(self.raw(), idx) }
    }

    pub(super) fn amsdu_addr(&self, idx: u32) -> Option<u32> {
        if idx >= dma::AMSDU_NPAGES {
            return None;
        }
        let mut addr = 0;
        // SAFETY: Only a complete page array can be published by dma. Start is
        // serialized with release. The bridge checks presence before indexing.
        unsafe { wed_rs_hw_amsdu(self.raw(), idx, &mut addr) }.then_some(addr)
    }

    pub(super) fn irq_error(&self, status: u32) {
        // SAFETY: The attachment covers this IRQ. This log path never sleeps.
        unsafe { wed_rs_hw_irq_error(self.raw(), status) }
    }

    pub(super) fn report_timeout(&self, queue: Queue, index: u32) {
        // SAFETY: The live device is used only for a fixed-format diagnostic.
        unsafe { wed_rs_hw_timeout(self.raw(), queue as u32, index) }
    }
}

/// Discriminants are shared with the C array selector and diagnostics.
#[derive(Clone, Copy)]
#[repr(u32)]
pub(super) enum Queue {
    Data = 0,
    Rro = 1,
    Page = 2,
    Indication = 3,
}

/// The MMIO window is valid until mt76 stops this queue. Only the three
/// documented offsets are exposed, with the MMIO ordering of Linux readl.
pub(super) struct Window<'a> {
    ring: NonNull<c_void>,
    _attachment: PhantomData<&'a ()>,
}

impl<'a> Window<'a> {
    fn lookup(d: &'a Device<'_>, queue: Queue, index: u32) -> Option<NonNull<c_void>> {
        // SAFETY: The C bridge checks array bounds on the live attachment.
        NonNull::new(unsafe { wed_rs_hw_ring(d.raw(), queue as u32, index) })
    }

    pub(super) fn configured(d: &'a Device<'_>, queue: Queue, index: u32) -> Option<Self> {
        let ring = Self::lookup(d, queue, index)?;
        // SAFETY: Lookup returned an embedded ring. mt76 serializes ring setup,
        // start and teardown. Only configured rings have a valid WPDMA mapping.
        unsafe { wed_rs_hw_configured(ring.as_ptr()) }.then_some(Self {
            ring,
            _attachment: PhantomData,
        })
    }

    /// # Safety
    /// `regs` must denote this queue's mapped WPDMA registers until mt76 stops it.
    pub(super) unsafe fn bind(
        d: &'a Device<'_>,
        queue: Queue,
        index: u32,
        regs: Raw,
    ) -> Option<Self> {
        let regs = NonNull::new(regs)?;
        let ring = Self::lookup(d, queue, index)?;
        // SAFETY: The caller lends the live mapping and serializes this setup
        // with teardown. Lookup checked the kernel array bounds.
        unsafe { wed_rs_hw_bind(ring.as_ptr(), regs.as_ptr()) };
        Some(Self {
            ring,
            _attachment: PhantomData,
        })
    }

    pub(super) fn publish(self) {
        // SAFETY: Only bound windows can reach this point. WPDMA base and count
        // have been copied to WED before setting the configuration flag.
        unsafe { wed_rs_hw_publish(self.ring.as_ptr()) }
    }

    pub(super) fn base(&self) -> u32 {
        // SAFETY: Base is the first word of this bound, live WPDMA window.
        unsafe { wed_rs_hw_wpdma_read(self.ring.as_ptr(), MTK_WED_RING_OFS_BASE) }
    }

    pub(super) fn count(&self) -> u32 {
        // SAFETY: Count is the second word of this bound, live WPDMA window.
        unsafe { wed_rs_hw_wpdma_read(self.ring.as_ptr(), MTK_WED_RING_OFS_COUNT) }
    }

    pub(super) fn head(&self) -> u32 {
        // SAFETY: CPU index is the third word of this bound, live WPDMA window.
        unsafe { wed_rs_hw_wpdma_read(self.ring.as_ptr(), MTK_WED_RING_OFS_CPU_IDX) }
    }
}
