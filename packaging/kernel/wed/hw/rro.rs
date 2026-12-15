// SPDX-License-Identifier: GPL-2.0-only
//! Reorder queue manager, WO configuration and the v3 page/indication path.

use super::{
    ETIMEDOUT,
    abi::{Queue, Window},
};
use crate::{Device, dma, field, regs::*};
use core::ffi::c_void;

pub(super) const RX_QUEUES: u32 = 2;
pub(super) const PAGE_QUEUES: u32 = 3;
const WO_CMD_WED_CFG: u32 = 0;
const EINVAL: i32 = -22;
const MIOD_COUNT: u32 = 16;
const MIOD_ENTRY_BYTES: u32 = 128;
const _: () = assert!(MIOD_COUNT * MIOD_ENTRY_BYTES == dma::MIOD_BYTES);

// The firmware receives two (base, count, stride) tuples, a zero WED word and
// a version byte padded to 32 bits. Explicit bytes avoid sending ABI padding.
const WO_CONFIG: [[u8; 4]; 8] = [
    MTK_WED_WOCPU_VIEW_MIOD_BASE.to_le_bytes(),
    MIOD_COUNT.to_le_bytes(),
    MIOD_ENTRY_BYTES.to_le_bytes(),
    (MTK_WED_WOCPU_VIEW_MIOD_BASE + dma::MIOD_BYTES).to_le_bytes(),
    dma::FB_CMD_CNT.to_le_bytes(),
    4u32.to_le_bytes(),
    [0; 4],
    [0; 4],
];

pub(super) fn notify_wo(d: &Device<'_>) -> Result<(), i32> {
    let ready = MTK_WED_EXT_INT_STATUS_WPDMA_MID_RDY;
    d.write(MTK_WED_EXT_INT_MASK1, ready);
    d.write(MTK_WED_EXT_INT_MASK2, ready);
    d.read(MTK_WED_EXT_INT_MASK1);
    d.read(MTK_WED_EXT_INT_MASK2);
    if d.version() >= 3 {
        d.write(MTK_WED_EXT_INT_MASK3, ready);
        d.read(MTK_WED_EXT_INT_MASK3);
    }
    match d.wo_send(WO_CMD_WED_CFG, WO_CONFIG.as_flattened(), true) {
        0 => Ok(()),
        err => Err(err),
    }
}

pub(super) fn init_queues(d: &Device<'_>) -> Result<(), i32> {
    // Each MIOD entry has a 112-byte input descriptor and 16-byte output.
    d.write(
        MTK_WED_RROQM_MIOD_CFG,
        field(MTK_WED_RROQM_MIOD_MID_DW, 112 / 4)
            | field(MTK_WED_RROQM_MIOD_MOD_DW, 16 / 4)
            | field(MTK_WED_RROQM_MIOD_ENTRY_DW, MIOD_ENTRY_BYTES / 4),
    );
    d.write(MTK_WED_RROQM_MIOD_CTRL0, d.miod_addr());
    d.write(
        MTK_WED_RROQM_MIOD_CTRL1,
        field(MTK_WED_RROQM_MIOD_CNT, MIOD_COUNT),
    );
    d.write(MTK_WED_RROQM_FDBK_CTRL0, d.fdbk_addr());
    d.write(
        MTK_WED_RROQM_FDBK_CTRL1,
        field(MTK_WED_RROQM_FDBK_CNT, dma::FB_CMD_CNT),
    );
    d.write(MTK_WED_RROQM_FDBK_CTRL2, 0);
    d.write(MTK_WED_RROQ_BASE_L, d.rroq_addr());
    d.set(
        MTK_WED_RROQM_RST_IDX,
        MTK_WED_RROQM_RST_IDX_MIOD | MTK_WED_RROQM_RST_IDX_FDBK,
    );
    d.write(MTK_WED_RROQM_RST_IDX, 0);
    d.write(MTK_WED_RROQM_MIOD_CTRL2, MIOD_COUNT - 1);
    d.set(MTK_WED_CTRL, MTK_WED_CTRL_RX_RRO_QM_EN);

    // Preserve the first sleep *before* reading. Use the same total time budget
    // as the WED busy poll so a stuck reset cannot hang a probe or SER forever.
    d.write(MTK_WED_RESET, MTK_WED_RESET_RX_ROUTE_QM);
    let start = d.time_us();
    loop {
        d.sleep_us(100, 200);
        if d.read(MTK_WED_RESET) & MTK_WED_RESET_RX_ROUTE_QM == 0 {
            break;
        }
        if d.time_us().wrapping_sub(start) >= 1_500_000 {
            d.warn(c"RX_ROUTE_QM reset timed out");
            return Err(ETIMEDOUT);
        }
    }
    let port = 3 + d.index();
    if d.version() == 2 {
        d.clear(MTK_WED_RTQM_GLO_CFG, MTK_WED_RTQM_Q_RST);
        d.clear(MTK_WED_RTQM_GLO_CFG, MTK_WED_RTQM_TXDMAD_FPORT);
        d.set(MTK_WED_RTQM_GLO_CFG, field(MTK_WED_RTQM_TXDMAD_FPORT, port));
        d.clear(MTK_WED_RTQM_GLO_CFG, MTK_WED_RTQM_Q_RST);
    } else {
        d.set(
            MTK_WED_RTQM_ENQ_CFG0,
            field(MTK_WED_RTQM_ENQ_CFG_TXDMAD_FPORT, port),
        );
    }
    d.set(MTK_WED_CTRL, MTK_WED_CTRL_RX_ROUTE_QM_EN);
    Ok(())
}

pub(super) fn ready(d: &Device<'_>, queue: Queue, index: u32) -> bool {
    let Some(window) = Window::configured(d, queue, index) else {
        return false;
    };
    // mt76 reserves one slot to distinguish an empty ring from a full one.
    let size = d.rx_ring_size();
    if size < 2 {
        return false;
    }
    let full = size - 1;
    for _ in 0..3 {
        if window.head() == full {
            return true;
        }
        d.sleep_us(100_000, 200_000);
    }
    d.warn(c"rx dma enable failed");
    d.report_timeout(queue, index);
    false
}

pub(crate) fn start_hw_rro(d: &Device<'_>, mask: u32, reset: bool) {
    d.write(MTK_WED_WPDMA_INT_MASK, mask);
    d.write(MTK_WED_INT_MASK, mask);
    if !d.rx_capable() || !d.hw_rro() {
        return;
    }
    if reset {
        d.set(MTK_WED_RRO_MSDU_PG_RING2_CFG, MTK_WED_RRO_MSDU_PG_DRV_EN);
        return;
    }
    d.set(MTK_WED_RRO_RX_D_CFG(2), MTK_WED_RRO_MSDU_PG_DRV_CLR);
    d.write(MTK_WED_RRO_MSDU_PG_RING2_CFG, MTK_WED_RRO_MSDU_PG_DRV_CLR);
    d.write(
        MTK_WED_WPDMA_INT_CTRL_RRO_RX,
        MTK_WED_WPDMA_INT_CTRL_RRO_RX0_EN
            | MTK_WED_WPDMA_INT_CTRL_RRO_RX0_CLR
            | MTK_WED_WPDMA_INT_CTRL_RRO_RX1_EN
            | MTK_WED_WPDMA_INT_CTRL_RRO_RX1_CLR
            | field(MTK_WED_WPDMA_INT_CTRL_RRO_RX0_DONE_TRIG, d.rro_irq0())
            | field(MTK_WED_WPDMA_INT_CTRL_RRO_RX1_DONE_TRIG, d.rro_irq1()),
    );
    d.write(
        MTK_WED_WPDMA_INT_CTRL_RRO_MSDU_PG,
        MTK_WED_WPDMA_INT_CTRL_RRO_PG0_EN
            | MTK_WED_WPDMA_INT_CTRL_RRO_PG0_CLR
            | MTK_WED_WPDMA_INT_CTRL_RRO_PG1_EN
            | MTK_WED_WPDMA_INT_CTRL_RRO_PG1_CLR
            | MTK_WED_WPDMA_INT_CTRL_RRO_PG2_EN
            | MTK_WED_WPDMA_INT_CTRL_RRO_PG2_CLR
            | field(MTK_WED_WPDMA_INT_CTRL_RRO_PG0_DONE_TRIG, d.pg_irq0())
            | field(MTK_WED_WPDMA_INT_CTRL_RRO_PG1_DONE_TRIG, d.pg_irq1())
            | field(MTK_WED_WPDMA_INT_CTRL_RRO_PG2_DONE_TRIG, d.pg_irq2()),
    );
    // The WM firmware must be loaded before enabling the MSDU page driver.
    d.set(MTK_WED_RRO_MSDU_PG_RING2_CFG, MTK_WED_RRO_MSDU_PG_DRV_EN);
    for i in 0..RX_QUEUES {
        ready(d, Queue::Rro, i);
    }
    for i in 0..PAGE_QUEUES {
        ready(d, Queue::Page, i);
    }
}

fn redirect(d: &Device<'_>, window: Window<'_>, target: u32) {
    d.write(target + MTK_WED_RING_OFS_BASE, window.base());
    d.write(target + MTK_WED_RING_OFS_COUNT, window.count());
    window.publish();
}

/// # Safety
/// mt76 must provide the mapped RX data ring until teardown and serialize setup.
pub(crate) unsafe fn rro_rx_ring_setup(d: &Device<'_>, idx: u32, regs: *mut c_void) {
    // SAFETY: Forward the callback's mapping contract. The bridge checks idx.
    if let Some(window) = unsafe { Window::bind(d, Queue::Rro, idx, regs) } {
        redirect(d, window, MTK_WED_RRO_RX_D_RX(idx));
    }
}

/// # Safety
/// mt76 must provide the mapped page ring until teardown and serialize setup.
pub(crate) unsafe fn msdu_pg_rx_ring_setup(d: &Device<'_>, idx: u32, regs: *mut c_void) {
    // SAFETY: Forward the callback's mapping contract. The bridge checks idx.
    if let Some(window) = unsafe { Window::bind(d, Queue::Page, idx, regs) } {
        redirect(d, window, MTK_WED_RRO_MSDU_PG_CTRL0(idx));
    }
}

// The address table shares a retry counter across groups. Packet number checks
// have one counter per session. At the last retry the original reports timeout
// even when the final read sees ready, so preserve both read count and warning.
fn table_ready(d: &Device<'_>, reg: u32, flag: u32, retries: &mut u32) -> bool {
    while d.read(reg) & flag == 0 && *retries < 100 {
        *retries += 1;
    }
    *retries < 100
}

/// # Safety
/// mt76 must provide the mapped indication ring until teardown and serialize setup.
pub(crate) unsafe fn ind_rx_ring_setup(d: &Device<'_>, regs: *mut c_void) -> i32 {
    // SAFETY: The callback lends the command ring register window.
    let Some(window) = (unsafe { Window::bind(d, Queue::Indication, 0, regs) }) else {
        return EINVAL;
    };
    // The hardware sequence samples COUNT once before mirroring BASE and COUNT.
    window.count();
    d.write(
        MTK_WED_IND_CMD_RX_CTRL1 + MTK_WED_RING_OFS_BASE,
        window.base() & !0xf,
    );
    d.write(
        MTK_WED_IND_CMD_RX_CTRL1 + MTK_WED_RING_OFS_COUNT,
        window.count(),
    );
    d.write(MTK_WED_RRO_CFG0, d.phy_base().wrapping_add(d.ack_sn_addr()));
    d.write(
        MTK_WED_RRO_CFG1,
        field(MTK_WED_RRO_CFG1_MAX_WIN_SZ, d.window_size())
            | field(MTK_WED_RRO_CFG1_PARTICL_SE_ID, d.particular_sid()),
    );
    d.write(MTK_WED_ADDR_ELEM_CFG0, d.particular_addr());

    let mut retries = 0;
    for i in 0..d.session_groups() as u8 {
        d.write(
            MTK_WED_RADDR_ELEM_TBL_WDATA,
            (d.address_element(i) >> 4) as u32,
        );
        d.write(
            MTK_WED_ADDR_ELEM_TBL_CFG,
            MTK_WED_ADDR_ELEM_TBL_WR | field(MTK_WED_ADDR_ELEM_TBL_OFFSET, u32::from(i)),
        );
        if !table_ready(
            d,
            MTK_WED_ADDR_ELEM_TBL_CFG,
            MTK_WED_ADDR_ELEM_TBL_WR_RDY,
            &mut retries,
        ) {
            d.warn(c"write ba session base failed");
        }
    }
    for sid in 0..d.particular_sid() {
        let mut pn_retries = 0;
        d.write(MTK_WED_PN_CHECK_WDATA_M, MTK_WED_PN_CHECK_IS_FIRST);
        d.write(
            MTK_WED_PN_CHECK_CFG,
            MTK_WED_PN_CHECK_WR | field(MTK_WED_PN_CHECK_SE_ID, sid),
        );
        if !table_ready(
            d,
            MTK_WED_PN_CHECK_CFG,
            MTK_WED_PN_CHECK_WR_RDY,
            &mut pn_retries,
        ) {
            d.report_timeout(Queue::Indication, sid);
        }
    }
    d.write(MTK_WED_RX_IND_CMD_CNT0, MTK_WED_RX_IND_CMD_DBG_CNT_EN);
    d.set(MTK_WED_CTRL, MTK_WED_CTRL_WED_RX_IND_CMD_EN);
    0
}
