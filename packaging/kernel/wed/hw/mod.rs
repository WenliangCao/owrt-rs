// SPDX-License-Identifier: GPL-2.0-only
//! WED/WDMA start sequencing. All ring storage belongs to `dma`. Configure
//! buffer managers while paused, wait for WO, then hand ownership to DMA.

mod abi;
mod irq;
mod rro;

use crate::{Device, dma, field, regs::*, reset};
use abi::Queue;
pub(crate) use irq::{irq_get, irq_set_mask, set_ext_int};
pub(crate) use rro::{ind_rx_ring_setup, msdu_pg_rx_ring_setup, rro_rx_ring_setup, start_hw_rro};

const ETIMEDOUT: i32 = -110;
// MT_WPDMA_GLO_CFG in the mt76 register window.
const WFDMA_RX_DMA_EN: u32 = 1 << 2;

fn configure_bus(d: &Device<'_>) {
    if !d.pcie() {
        d.set(MTK_WED_WPDMA_INT_CTRL, MTK_WED_WPDMA_INT_CTRL_SIG_SRC);
        return;
    }
    if d.version() == 2 && !d.enable_pcie() {
        return;
    }
    // MSI uses PCIe's MSI status and enable registers, INTx its legacy pair.
    let (mask, status, trigger) = if d.msi() != 0 {
        (0xc08, 0xc04, 1 << 8)
    } else {
        (0x180, 0x184, 1 << 24)
    };
    let base = d.pcie_base();
    d.write(MTK_WED_PCIE_CFG_INTM, base | mask);
    d.write(MTK_WED_PCIE_CFG_BASE, base | status);
    d.write(MTK_WED_PCIE_INT_TRIGGER, trigger);
    d.write(
        MTK_WED_PCIE_INT_CTRL,
        field(MTK_WED_PCIE_INT_CTRL_POLL_EN, 2),
    );
    d.set(
        MTK_WED_PCIE_INT_CTRL,
        MTK_WED_PCIE_INT_CTRL_MSK_EN_POLA
            | MTK_WED_PCIE_INT_CTRL_MSK_IRQ_FILTER
            | field(MTK_WED_PCIE_INT_CTRL_SRC_SEL, d.index()),
    );
}

fn redirect_wpdma(d: &Device<'_>) {
    if d.version() == 1 {
        d.write(MTK_WED_WPDMA_CFG_BASE, d.wpdma_phys());
        return;
    }
    configure_bus(d);
    d.write(MTK_WED_WPDMA_CFG_BASE, d.wpdma_int());
    d.write(MTK_WED_WPDMA_CFG_INT_MASK, d.wpdma_mask());
    d.write(MTK_WED_WPDMA_CFG_TX, d.wpdma_tx());
    d.write(MTK_WED_WPDMA_CFG_TX_FREE, d.wpdma_txfree());
    if !d.rx_capable() {
        return;
    }
    d.write(MTK_WED_WPDMA_RX_GLO_CFG, d.wpdma_rx_glo());
    d.write(d.rx_reg0(), d.wpdma_rx0());
    if d.version() >= 3 {
        d.write(d.rx_reg1(), d.wpdma_rx1());
    }
    if d.hw_rro() {
        d.write(MTK_WED_RRO_RX_D_CFG(0), d.wpdma_rro0());
        d.write(MTK_WED_RRO_RX_D_CFG(1), d.wpdma_rro1());
        for i in 0..rro::PAGE_QUEUES {
            d.write(
                MTK_WED_RRO_MSDU_PG_RING_CFG(i),
                d.wpdma_rx_pg().wrapping_add(i * 0x10),
            );
        }
    }
}

pub(crate) fn init_early(d: &Device<'_>) -> Result<(), i32> {
    reset::deinit(d);
    if !reset::reset(d, MTK_WED_RESET_WED) {
        return Err(ETIMEDOUT);
    }
    redirect_wpdma(d);
    let mut mask = MTK_WED_WDMA_GLO_CFG_BT_SIZE;
    let mut set = field(mask, 2);
    if d.version() < 3 {
        mask |=
            MTK_WED_WDMA_GLO_CFG_DYNAMIC_DMAD_RECYCLE | MTK_WED_WDMA_GLO_CFG_RX_DIS_FSM_AUTO_IDLE;
        set |= MTK_WED_WDMA_GLO_CFG_DYNAMIC_SKIP_DMAD_PREP | MTK_WED_WDMA_GLO_CFG_IDLE_DMAD_SUPPLY;
    }
    d.update(MTK_WED_WDMA_GLO_CFG, mask, set);
    if d.version() == 1 {
        // MT7622 encodes two WDMA register offsets in each word.
        let offset = if d.index() == 0 { 0 } else { 0x0400_0400 };
        d.wdma_set(
            MTK_WDMA_GLO_CFG,
            MTK_WDMA_GLO_CFG_RX_INFO1_PRERES
                | MTK_WDMA_GLO_CFG_RX_INFO2_PRERES
                | MTK_WDMA_GLO_CFG_RX_INFO3_PRERES,
        );
        d.write(MTK_WED_WDMA_OFFSET0, 0x2a04_2a20 + offset);
        d.write(MTK_WED_WDMA_OFFSET1, 0x2900_2800 + offset);
        d.write(MTK_WED_PCIE_CFG_BASE, 0x1a14_3000 + d.index() * 0x2000);
    } else {
        d.write(MTK_WED_WDMA_CFG_BASE, d.wdma_base());
        d.set(MTK_WED_CTRL, MTK_WED_CTRL_ETH_DMAD_FMT);
        d.write(
            MTK_WED_WDMA_OFFSET0,
            field(MTK_WED_WDMA_OFST0_GLO_INTS, MTK_WDMA_INT_STATUS)
                | field(MTK_WED_WDMA_OFST0_GLO_CFG, MTK_WDMA_GLO_CFG),
        );
        d.write(
            MTK_WED_WDMA_OFFSET1,
            field(MTK_WED_WDMA_OFST1_TX_CTRL, MTK_WDMA_RING_TX(0))
                | field(MTK_WED_WDMA_OFST1_RX_CTRL, MTK_WDMA_RING_RX(0)),
        );
    }
    Ok(())
}

fn tx_buffer_manager(d: &Device<'_>) -> Result<(), i32> {
    d.write(MTK_WED_TX_BM_BASE, d.tx_bm_addr());
    d.write(MTK_WED_TX_BM_BUF_LEN, dma::TX_PACKET_BYTES);
    if d.version() < 3 {
        let groups = d.tx_bm_size() / dma::TX_GROUP;
        d.write(
            MTK_WED_TX_BM_CTRL,
            MTK_WED_TX_BM_CTRL_PAUSE
                | field(MTK_WED_TX_BM_CTRL_VLD_GRP_NUM, groups)
                | field(MTK_WED_TX_BM_CTRL_RSV_GRP_NUM, dma::RESERVED_GROUPS),
        );
        if d.version() == 1 {
            d.write(
                MTK_WED_TX_BM_DYN_THR,
                field(MTK_WED_TX_BM_DYN_THR_LO, 1) | MTK_WED_TX_BM_DYN_THR_HI,
            );
        } else {
            d.write(MTK_WED_TX_TKID_DYN_THR, MTK_WED_TX_TKID_DYN_THR_HI);
            d.write(MTK_WED_TX_BM_DYN_THR, MTK_WED_TX_BM_DYN_THR_HI_V2);
            d.write(
                MTK_WED_TX_TKID_CTRL,
                MTK_WED_TX_TKID_CTRL_PAUSE
                    | field(MTK_WED_TX_TKID_CTRL_VLD_GRP_NUM, groups)
                    | field(MTK_WED_TX_TKID_CTRL_RSV_GRP_NUM, groups),
            );
        }
    }
    let start = d.token_start();
    // dma::tx_buffer_alloc verified this non-empty inclusive 16-bit interval.
    let end = start + d.nbuf() - 1;
    d.write(
        d.tx_bm_reg(),
        field(MTK_WED_TX_BM_TKID_START, start) | field(MTK_WED_TX_BM_TKID_END, end),
    );
    if !reset::reset(d, MTK_WED_RESET_TX_BM) {
        return Err(ETIMEDOUT);
    }
    if d.version() >= 3 {
        let groups = d.nbuf() / dma::TX_GROUP;
        d.clear(MTK_WED_TX_BM_CTRL, MTK_WED_TX_BM_CTRL_LEGACY_EN);
        d.write(
            MTK_WED_TX_TKID_CTRL,
            MTK_WED_TX_TKID_CTRL_PAUSE
                | field(MTK_WED_TX_TKID_CTRL_VLD_GRP_NUM_V3, groups)
                | field(MTK_WED_TX_TKID_CTRL_RSV_GRP_NUM_V3, groups),
        );
        d.set(MTK_WED_TX_TKID_CTRL, MTK_WED_TX_TKID_CTRL_FREE_FORMAT);
        d.write(
            MTK_WED_TX_BM_INIT_PTR,
            dma::TX_BM_PKT_CNT | MTK_WED_TX_BM_INIT_SW_TAIL_IDX,
        );
    }
    Ok(())
}

fn rx_buffer_manager(d: &Device<'_>) {
    d.write(
        MTK_WED_WPDMA_RX_D_RST_IDX,
        MTK_WED_WPDMA_RX_D_RST_CRX_IDX | MTK_WED_WPDMA_RX_D_RST_DRV_IDX,
    );
    d.write(MTK_WED_WPDMA_RX_D_RST_IDX, 0);
    for index in [
        MTK_WED_WPDMA_RX_D_PREF_RX0_SIDX,
        MTK_WED_WPDMA_RX_D_PREF_RX1_SIDX,
    ] {
        d.set(index, MTK_WED_WPDMA_RX_D_PREF_SIDX_IDX_CLR);
        d.clear(index, MTK_WED_WPDMA_RX_D_PREF_SIDX_IDX_CLR);
    }
    d.set(
        MTK_WED_WPDMA_RX_D_PREF_FIFO_CFG,
        MTK_WED_WPDMA_RX_D_PREF_FIFO_CFG_R0_CLR | MTK_WED_WPDMA_RX_D_PREF_FIFO_CFG_R1_CLR,
    );
    d.write(MTK_WED_WPDMA_RX_D_PREF_FIFO_CFG, 0);
    d.write(
        MTK_WED_RX_BM_RX_DMAD,
        field(MTK_WED_RX_BM_RX_DMAD_SDL0, d.rx_size()),
    );
    d.write(MTK_WED_RX_BM_BASE, d.rx_bm_addr());
    d.write(
        MTK_WED_RX_BM_INIT_PTR,
        MTK_WED_RX_BM_INIT_SW_TAIL | field(MTK_WED_RX_BM_SW_TAIL, d.rx_npkt()),
    );
    d.write(
        MTK_WED_RX_BM_DYN_ALLOC_TH,
        field(MTK_WED_RX_BM_DYN_ALLOC_TH_H, 0xffff),
    );
    d.set(MTK_WED_CTRL, MTK_WED_CTRL_WED_RX_BM_EN);
    if d.hw_rro() {
        d.set(
            MTK_WED_RRO_PG_BM_RX_DMAM,
            field(MTK_WED_RRO_PG_BM_RX_SDL0, dma::RRO_BYTES),
        );
        d.write(MTK_WED_RRO_PG_BM_BASE, d.pg_bm_addr());
        d.write(
            MTK_WED_RRO_PG_BM_INIT_PTR,
            MTK_WED_RRO_PG_BM_INIT_SW_TAIL_IDX
                | field(MTK_WED_RRO_PG_BM_SW_TAIL_IDX, dma::RX_PG_BM_CNT),
        );
        d.set(MTK_WED_CTRL, MTK_WED_CTRL_WED_RX_PG_BM_EN);
    }
}

fn init_once(d: &Device<'_>) -> Result<(), i32> {
    if d.init_done() {
        return Ok(());
    }
    set_ext_int(d, false);
    tx_buffer_manager(d)?;
    if d.version() == 1 {
        d.set(
            MTK_WED_CTRL,
            MTK_WED_CTRL_WED_TX_BM_EN | MTK_WED_CTRL_WED_TX_FREE_AGENT_EN,
        );
    } else if d.rx_capable() {
        rx_buffer_manager(d);
        rro::init_queues(d)?;
    }
    d.clear(MTK_WED_TX_BM_CTRL, MTK_WED_TX_BM_CTRL_PAUSE);
    if d.version() != 1 {
        d.clear(MTK_WED_TX_TKID_CTRL, MTK_WED_TX_TKID_CTRL_PAUSE);
    }
    d.set_init_done(true);
    Ok(())
}

pub(crate) fn set_512_support(d: &Device<'_>, enabled: bool) {
    if d.version() != 2 {
        return;
    }
    // On v2 overwrite TXD word 9 while the 512-WCID TXP format is installed.
    if enabled {
        d.write(MTK_WED_TXDP_CTRL, MTK_WED_TXDP_DW9_OVERWR);
        d.write(MTK_WED_TXP_DW1, field(MTK_WED_WPDMA_WRITE_TXP, 0x0103));
    } else {
        d.write(MTK_WED_TXP_DW1, field(MTK_WED_WPDMA_WRITE_TXP, 0x0100));
        d.clear(MTK_WED_TXDP_CTRL, MTK_WED_TXDP_DW9_OVERWR);
    }
}

fn amsdu(d: &Device<'_>) {
    for i in 0..dma::AMSDU_NPAGES {
        let Some(addr) = d.amsdu_addr(i) else { return };
        d.write(MTK_WED_AMSDU_HIFTXD_BASE_L(i), addr);
    }
    d.write(
        MTK_WED_AMSDU_STA_INFO_INIT,
        MTK_WED_AMSDU_STA_RMVL
            | MTK_WED_AMSDU_STA_WTBL_HDRT_MODE
            | field(MTK_WED_AMSDU_STA_MAX_AMSDU_LEN, d.amsdu_max_len() >> 8)
            | field(MTK_WED_AMSDU_STA_MAX_AMSDU_NUM, d.amsdu_max_subframes()),
    );
    d.write(MTK_WED_AMSDU_STA_INFO, MTK_WED_AMSDU_STA_INFO_DO_INIT);
    if reset::poll_busy(d, MTK_WED_AMSDU_STA_INFO, MTK_WED_AMSDU_STA_INFO_DO_INIT) {
        d.warn(c"amsdu initialization failed");
        return;
    }
    d.set(
        MTK_WED_AMSDU_HIFTXD_CFG,
        field(MTK_WED_AMSDU_HIFTXD_SRC, d.index()),
    );
    d.set(MTK_WED_AMSDU_PSE, MTK_WED_AMSDU_PSE_RESET);
    if reset::poll_busy(d, MTK_WED_MON_AMSDU_QMEM_STS1, 1 << 29) {
        d.warn(c"mtk_wed_amsdu_init: amsdu qmem initialization failed");
        return;
    }
    // Kite and Eagle E1 PCIe1 TX ring 22 flow control workaround.
    if matches!(d.device_id(), 0x7991 | 0x7992) {
        d.clear(MTK_WED_AMSDU_FIFO, MTK_WED_AMSDU_IS_PRIOR0_RING);
    }
    d.set(MTK_WED_CTRL, MTK_WED_CTRL_TX_AMSDU_EN);
}

fn enable_dma(d: &Device<'_>) {
    let wpdma = MTK_WED_WPDMA_GLO_CFG_TX_DRV_EN | MTK_WED_WPDMA_GLO_CFG_RX_DRV_EN;
    if d.version() < 3 {
        d.set(MTK_WED_WPDMA_INT_CTRL, MTK_WED_WPDMA_INT_CTRL_SUBRT_ADV);
        d.set(MTK_WED_WPDMA_GLO_CFG, wpdma);
        d.wdma_set(
            MTK_WDMA_GLO_CFG,
            MTK_WDMA_GLO_CFG_TX_DMA_EN
                | MTK_WDMA_GLO_CFG_RX_INFO1_PRERES
                | MTK_WDMA_GLO_CFG_RX_INFO2_PRERES,
        );
        d.set(MTK_WED_WPDMA_CTRL, MTK_WED_WPDMA_CTRL_SDL1_FIXED);
    } else {
        d.set(
            MTK_WED_WPDMA_GLO_CFG,
            wpdma | MTK_WED_WPDMA_GLO_CFG_RX_DDONE2_WR,
        );
        d.wdma_set(MTK_WDMA_GLO_CFG, MTK_WDMA_GLO_CFG_TX_DMA_EN);
    }
    if WDMA_RING_FIXES_25127 && d.version() == 2 {
        // Set just the reserved-buffer field before the global DMA enable.
        let cfg = d.wdma_read(MTK_WDMA_GLO_CFG);
        d.wdma_write(
            MTK_WDMA_GLO_CFG,
            (cfg & !WDMA_V2_RESV_MASK) | field(WDMA_V2_RESV_MASK, 0x80),
        );
    }
    d.set(
        MTK_WED_GLO_CFG,
        MTK_WED_GLO_CFG_TX_DMA_EN | MTK_WED_GLO_CFG_RX_DMA_EN,
    );
    d.set(MTK_WED_WDMA_GLO_CFG, MTK_WED_WDMA_GLO_CFG_RX_DRV_EN);
    if d.version() == 1 {
        d.wdma_set(MTK_WDMA_GLO_CFG, MTK_WDMA_GLO_CFG_RX_INFO3_PRERES);
        return;
    }
    d.set(
        MTK_WED_WPDMA_GLO_CFG,
        MTK_WED_WPDMA_GLO_CFG_RX_DRV_R0_PKT_PROC | MTK_WED_WPDMA_GLO_CFG_RX_DRV_R0_CRX_SYNC,
    );
    if d.version() >= 3 {
        d.set(
            MTK_WED_WDMA_RX_PREF_CFG,
            field(MTK_WED_WDMA_RX_PREF_BURST_SIZE, 0x10) | field(MTK_WED_WDMA_RX_PREF_LOW_THRES, 8),
        );
        d.clear(MTK_WED_WDMA_RX_PREF_CFG, MTK_WED_WDMA_RX_PREF_DDONE2_EN);
        d.set(MTK_WED_WDMA_RX_PREF_CFG, MTK_WED_WDMA_RX_PREF_EN);
        d.clear(
            MTK_WED_WPDMA_GLO_CFG,
            MTK_WED_WPDMA_GLO_CFG_TX_DDONE_CHK_LAST,
        );
        d.set(
            MTK_WED_WPDMA_GLO_CFG,
            MTK_WED_WPDMA_GLO_CFG_TX_DDONE_CHK
                | MTK_WED_WPDMA_GLO_CFG_RX_DRV_EVENT_PKT_FMT_CHK
                | MTK_WED_WPDMA_GLO_CFG_RX_DRV_UNS_VER_FORCE_4,
        );
        d.wdma_set(MTK_WDMA_PREF_RX_CFG, MTK_WDMA_PREF_RX_CFG_PREF_EN);
        d.wdma_set(MTK_WDMA_WRBK_RX_CFG, MTK_WDMA_WRBK_RX_CFG_WRBK_EN);
    }
    d.clear(
        MTK_WED_WPDMA_GLO_CFG,
        MTK_WED_WPDMA_GLO_CFG_TX_TKID_KEEP | MTK_WED_WPDMA_GLO_CFG_TX_DMAD_DW3_PREV,
    );
    if !d.rx_capable() {
        return;
    }
    d.set(
        MTK_WED_WDMA_GLO_CFG,
        MTK_WED_WDMA_GLO_CFG_TX_DRV_EN | MTK_WED_WDMA_GLO_CFG_TX_DDONE_CHK,
    );
    d.clear(MTK_WED_WPDMA_RX_D_GLO_CFG, MTK_WED_WPDMA_RX_D_RXD_READ_LEN);
    d.set(
        MTK_WED_WPDMA_RX_D_GLO_CFG,
        MTK_WED_WPDMA_RX_D_RX_DRV_EN
            | field(MTK_WED_WPDMA_RX_D_RXD_READ_LEN, 0x18)
            | field(MTK_WED_WPDMA_RX_D_INIT_PHASE_RXEN_SEL, 2),
    );
    if d.version() >= 3 {
        d.set(
            MTK_WED_WPDMA_RX_D_PREF_CFG,
            MTK_WED_WPDMA_RX_D_PREF_EN
                | field(MTK_WED_WPDMA_RX_D_PREF_BURST_SIZE, 0x10)
                | field(MTK_WED_WPDMA_RX_D_PREF_LOW_THRES, 8),
        );
        d.set(MTK_WED_RRO_RX_D_CFG(2), MTK_WED_RRO_RX_D_DRV_EN);
        d.wdma_set(MTK_WDMA_PREF_TX_CFG, MTK_WDMA_PREF_TX_CFG_PREF_EN);
        d.wdma_set(MTK_WDMA_WRBK_TX_CFG, MTK_WDMA_WRBK_TX_CFG_WRBK_EN);
    }
    for i in 0..rro::RX_QUEUES {
        if rro::ready(d, Queue::Data, i) {
            let reg = d.wpdma_rx_glo().wrapping_sub(d.phy_base());
            d.wifi_write(reg, d.wifi_read(reg) | WFDMA_RX_DMA_EN);
        }
    }
}

/// Attach and SER both reach this point. Buffer ownership stays with the rings
/// on error. The caller must quiesce the engines before freeing any descriptors.
pub(crate) fn start(d: &Device<'_>, mask: u32) -> Result<(), i32> {
    if d.rx_capable() {
        dma::rx_buffer_alloc(d)?;
    }
    dma::ensure_wdma_rx(d)?;
    if d.hw_rro() {
        for i in 0..rro::PAGE_QUEUES {
            let count = MTK_WED_RRO_MSDU_PG_CTRL0(i) + MTK_WED_RING_OFS_COUNT;
            if d.read(count) == 0 {
                d.write(count, 1);
            }
        }
    }
    init_once(d)?;
    irq::configure(d, mask);
    set_ext_int(d, true);
    if d.version() == 1 {
        let val =
            d.wpdma_phys() | MTK_PCIE_MIRROR_MAP_EN | field(MTK_PCIE_MIRROR_MAP_WED_ID, d.index());
        d.mirror_write(d.index() * 4, val);
    } else if d.rx_capable() {
        rro::notify_wo(d)?;
    }
    set_512_support(d, d.wcid_512() != 0);
    amsdu(d);
    enable_dma(d);
    d.set_running(true);
    Ok(())
}
