// SPDX-License-Identifier: GPL-2.0-only
//! Stop, detach and system error recovery (SER). All polling occurs in
//! process context. FE waits for mt76 to finish `reset_dma` while holding
//! the binding mutex. The registry is unlocked during the WLAN callback.
#![forbid(unsafe_code)]

use crate::{Device, dma, hw, regs::*};

const ETIMEDOUT: i32 = -110;

// Keep the Linux 6.12.112 poll budgets. They control both when a driver
// switches from index to block reset and how long FE waits for recovery.
const BUSY_DELAY_US: u32 = 15_000;
const BUSY_TIMEOUT_US: u32 = 100 * BUSY_DELAY_US;
const RESET_TIMEOUT_US: u32 = 1_000;
const WDMA_TIMEOUT_US: u32 = 10_000;
const WO_DISABLE_DELAY_US: u32 = 100;
const WO_DISABLE_TIMEOUT_US: u32 = 2_000_000;

// MTK_WED_WO_CMD_CHANGE_STATE in linux/soc/mediatek/mtk_wed.h, with
// enum mtk_wed_wo_state and SCR[WO_STATUS] from mtk_wed_wo.h.
const WO_CHANGE_STATE: u32 = 14;
const WO_STATUS: u32 = MTK_WED_SCR0 + 4;
const WO_DISABLE_DONE: u32 = 1;

#[repr(u8)]
enum WoState {
    Enable = 2,
    Disable = 3,
    SerReset = 6,
}

fn change_state(d: &Device<'_>, state: WoState) -> Result<(), i32> {
    let wait = !matches!(state, WoState::Disable);
    match d.wo_send(WO_CHANGE_STATE, &[state as u8], wait) {
        0 => Ok(()),
        error => Err(error),
    }
}

/// Wait for a normally self-clearing bit. A set bit at timeout requests
/// a block reset in the calling sequence, where the hardware supports it.
#[must_use]
pub(crate) fn poll_busy(d: &Device<'_>, reg: u32, mask: u32) -> bool {
    !d.poll(reg, mask, 0, BUSY_DELAY_US, BUSY_TIMEOUT_US)
}

/// Request a self-clearing WED_RESET operation. A timeout leaves DMA
/// ownership unresolved. Pulse-only controls have their own sequence.
#[must_use]
pub(crate) fn reset(d: &Device<'_>, mask: u32) -> bool {
    // A zero readback after a rejected write is not an acknowledgement.
    if d.write_reset(mask).is_err() {
        d.warn(c"WED reset request failed");
        return false;
    }
    let done = d.poll(MTK_WED_RESET, mask, 0, 0, RESET_TIMEOUT_US);
    if !done {
        d.warn(c"WED reset timed out");
    }
    done
}

fn reset_index(d: &Device<'_>, register: u32, bits: u32) {
    d.write(register, bits);
    d.write(register, 0);
}

fn pulse(d: &Device<'_>, register: u32, mask: u32) {
    d.set(register, mask);
    d.clear(register, mask);
}

pub(crate) fn stop(d: &Device<'_>) {
    d.clear(
        MTK_WED_WPDMA_GLO_CFG,
        MTK_WED_WPDMA_GLO_CFG_TX_DRV_EN | MTK_WED_WPDMA_GLO_CFG_RX_DRV_EN,
    );
    d.clear(MTK_WED_WDMA_GLO_CFG, MTK_WED_WDMA_GLO_CFG_RX_DRV_EN);
    d.clear(
        MTK_WED_GLO_CFG,
        MTK_WED_GLO_CFG_TX_DMA_EN | MTK_WED_GLO_CFG_RX_DMA_EN,
    );
    d.wdma_clear(
        MTK_WDMA_GLO_CFG,
        MTK_WDMA_GLO_CFG_TX_DMA_EN
            | MTK_WDMA_GLO_CFG_RX_INFO1_PRERES
            | MTK_WDMA_GLO_CFG_RX_INFO2_PRERES,
    );
    if d.version() == 1 {
        d.mirror_write(d.index() * 4, 0);
        d.wdma_clear(MTK_WDMA_GLO_CFG, MTK_WDMA_GLO_CFG_RX_INFO3_PRERES);
    } else {
        d.clear(
            MTK_WED_WPDMA_GLO_CFG,
            MTK_WED_WPDMA_GLO_CFG_RX_DRV_R0_PKT_PROC | MTK_WED_WPDMA_GLO_CFG_RX_DRV_R0_CRX_SYNC,
        );
        d.clear(MTK_WED_WPDMA_RX_D_GLO_CFG, MTK_WED_WPDMA_RX_D_RX_DRV_EN);
        d.clear(MTK_WED_WDMA_GLO_CFG, MTK_WED_WDMA_GLO_CFG_TX_DDONE_CHK);
        if d.version() >= 3 && d.rx_capable() {
            disable_prefetch(d);
        }
    }
    hw::set_512_support(d, false);
    hw::set_ext_int(d, false);
    d.write(MTK_WED_WPDMA_INT_TRIGGER, 0);
    d.write(MTK_WED_WDMA_INT_TRIGGER, 0);
    d.wdma_write(MTK_WDMA_INT_MASK, 0);
    d.wdma_write(MTK_WDMA_INT_GRP2, 0);
    if d.rx_capable() {
        d.write(MTK_WED_EXT_INT_MASK1, 0);
        d.write(MTK_WED_EXT_INT_MASK2, 0);
    }
    d.set_running(false);
}

pub(crate) fn deinit(d: &Device<'_>) {
    stop(d);
    d.clear(
        MTK_WED_CTRL,
        MTK_WED_CTRL_WDMA_INT_AGENT_EN
            | MTK_WED_CTRL_WPDMA_INT_AGENT_EN
            | MTK_WED_CTRL_WED_TX_BM_EN
            | MTK_WED_CTRL_WED_TX_FREE_AGENT_EN,
    );
    if d.version() == 1 {
        return;
    }
    d.clear(
        MTK_WED_CTRL,
        MTK_WED_CTRL_RX_ROUTE_QM_EN | MTK_WED_CTRL_WED_RX_BM_EN | MTK_WED_CTRL_RX_RRO_QM_EN,
    );
    if d.version() >= 3 {
        d.clear(MTK_WED_CTRL, MTK_WED_CTRL_TX_AMSDU_EN);
        d.clear(MTK_WED_RESET, MTK_WED_RESET_TX_AMSDU);
        d.clear(
            MTK_WED_PCIE_INT_CTRL,
            MTK_WED_PCIE_INT_CTRL_MSK_EN_POLA | MTK_WED_PCIE_INT_CTRL_MSK_IRQ_FILTER,
        );
    }
}

#[derive(Clone, Copy)]
enum Wdma {
    Rx,
    Tx,
}

// A global DMA timeout selects the hard-reset branch. A v3 prefetch or
// writeback timeout prevents reclaim, but leaves that branch unchanged.
struct WdmaIdle {
    engine: bool,
    pipeline: bool,
}

impl WdmaIdle {
    fn confirmed(&self) -> bool {
        self.engine && self.pipeline
    }
}

fn disable_prefetch(d: &Device<'_>) {
    d.wdma_clear(MTK_WDMA_PREF_TX_CFG, MTK_WDMA_PREF_TX_CFG_PREF_EN);
    d.wdma_clear(MTK_WDMA_PREF_RX_CFG, MTK_WDMA_PREF_RX_CFG_PREF_EN);
}

fn clear_fifo(d: &Device<'_>, reg: u32, bits: u32) {
    d.wdma_write(reg, bits);
    d.wdma_clear(reg, bits);
}

impl Wdma {
    fn wait_idle(self, d: &Device<'_>, reg: u32, busy: u32) -> bool {
        let idle = d.wdma_poll(reg, busy, 0, 0, WDMA_TIMEOUT_US);
        if !idle {
            d.warn(match self {
                Self::Rx => c"rx reset failed",
                Self::Tx => c"tx reset failed",
            });
        }
        idle
    }

    // Both directions share the v3 prefetch and writeback engines. Disable
    // each pair before polling either member, then clear only our FIFOs.
    fn reset_v3(self, d: &Device<'_>) -> bool {
        disable_prefetch(d);
        let mut idle = self.wait_idle(d, MTK_WDMA_PREF_TX_CFG, MTK_WDMA_PREF_TX_CFG_PREF_BUSY);
        idle &= self.wait_idle(d, MTK_WDMA_PREF_RX_CFG, MTK_WDMA_PREF_RX_CFG_PREF_BUSY);
        d.wdma_clear(MTK_WDMA_WRBK_TX_CFG, MTK_WDMA_WRBK_TX_CFG_WRBK_EN);
        d.wdma_clear(MTK_WDMA_WRBK_RX_CFG, MTK_WDMA_WRBK_RX_CFG_WRBK_EN);
        idle &= self.wait_idle(d, MTK_WDMA_WRBK_TX_CFG, MTK_WDMA_WRBK_TX_CFG_WRBK_BUSY);
        idle &= self.wait_idle(d, MTK_WDMA_WRBK_RX_CFG, MTK_WDMA_WRBK_RX_CFG_WRBK_BUSY);

        let (writeback, clear, pref_idx, wrbk_idx) = match self {
            Self::Rx => {
                clear_fifo(
                    d,
                    MTK_WDMA_PREF_RX_FIFO_CFG,
                    MTK_WDMA_PREF_RX_FIFO_CFG_RING0_CLEAR | MTK_WDMA_PREF_RX_FIFO_CFG_RING1_CLEAR,
                );
                clear_fifo(
                    d,
                    MTK_WDMA_XDMA_RX_FIFO_CFG,
                    MTK_WDMA_XDMA_RX_FIFO_CFG_RX_PAR_FIFO_CLEAR
                        | MTK_WDMA_XDMA_RX_FIFO_CFG_RX_CMD_FIFO_CLEAR
                        | MTK_WDMA_XDMA_RX_FIFO_CFG_RX_DMAD_FIFO_CLEAR
                        | MTK_WDMA_XDMA_RX_FIFO_CFG_RX_ARR_FIFO_CLEAR
                        | MTK_WDMA_XDMA_RX_FIFO_CFG_RX_LEN_FIFO_CLEAR
                        | MTK_WDMA_XDMA_RX_FIFO_CFG_RX_WID_FIFO_CLEAR
                        | MTK_WDMA_XDMA_RX_FIFO_CFG_RX_BID_FIFO_CLEAR,
                );
                (
                    [MTK_WDMA_WRBK_RX_FIFO_CFG(0), MTK_WDMA_WRBK_RX_FIFO_CFG(1)],
                    MTK_WDMA_WRBK_RX_FIFO_CFG_RING_CLEAR,
                    MTK_WDMA_PREF_SIDX_CFG_RX_RING_CLEAR,
                    MTK_WDMA_WRBK_SIDX_CFG_RX_RING_CLEAR,
                )
            }
            Self::Tx => {
                clear_fifo(
                    d,
                    MTK_WDMA_PREF_TX_FIFO_CFG,
                    MTK_WDMA_PREF_TX_FIFO_CFG_RING0_CLEAR | MTK_WDMA_PREF_TX_FIFO_CFG_RING1_CLEAR,
                );
                clear_fifo(
                    d,
                    MTK_WDMA_XDMA_TX_FIFO_CFG,
                    MTK_WDMA_XDMA_TX_FIFO_CFG_TX_PAR_FIFO_CLEAR
                        | MTK_WDMA_XDMA_TX_FIFO_CFG_TX_CMD_FIFO_CLEAR
                        | MTK_WDMA_XDMA_TX_FIFO_CFG_TX_DMAD_FIFO_CLEAR
                        | MTK_WDMA_XDMA_TX_FIFO_CFG_TX_ARR_FIFO_CLEAR,
                );
                (
                    [MTK_WDMA_WRBK_TX_FIFO_CFG(0), MTK_WDMA_WRBK_TX_FIFO_CFG(1)],
                    MTK_WDMA_WRBK_TX_FIFO_CFG_RING_CLEAR,
                    MTK_WDMA_PREF_SIDX_CFG_TX_RING_CLEAR,
                    MTK_WDMA_WRBK_SIDX_CFG_TX_RING_CLEAR,
                )
            }
        };
        // Keep both CLEAR bits asserted together before dropping either.
        for reg in writeback {
            d.wdma_write(reg, clear);
        }
        for reg in writeback {
            d.wdma_clear(reg, clear);
        }
        clear_fifo(d, MTK_WDMA_PREF_SIDX_CFG, pref_idx);
        clear_fifo(d, MTK_WDMA_WRBK_SIDX_CFG, wrbk_idx);
        idle
    }

    fn reset(self, d: &Device<'_>) -> WdmaIdle {
        let (enable, busy, index) = match self {
            Self::Rx => (
                MTK_WDMA_GLO_CFG_RX_DMA_EN,
                MTK_WDMA_GLO_CFG_RX_DMA_BUSY,
                MTK_WDMA_RESET_IDX_RX,
            ),
            Self::Tx => (
                MTK_WDMA_GLO_CFG_TX_DMA_EN,
                MTK_WDMA_GLO_CFG_TX_DMA_BUSY,
                MTK_WDMA_RESET_IDX_TX,
            ),
        };
        d.wdma_clear(MTK_WDMA_GLO_CFG, enable);
        let engine = self.wait_idle(d, MTK_WDMA_GLO_CFG, busy);
        let pipeline = d.version() < 3 || self.reset_v3(d);
        d.wdma_write(MTK_WDMA_RESET_IDX, index);
        d.wdma_write(MTK_WDMA_RESET_IDX, 0);
        for i in 0..2 {
            let base = match self {
                // .7 resets the CPU index of allocated rings, never empty ones.
                Self::Rx if dma::has_rx_wdma(d, i) != WDMA_RING_FIXES_25127 => continue,
                Self::Rx => MTK_WDMA_RING_RX(i),
                Self::Tx => MTK_WDMA_RING_TX(i),
            };
            d.wdma_write(base + MTK_WED_RING_OFS_CPU_IDX, 0);
        }
        WdmaIdle { engine, pipeline }
    }
}

/// Disable external WDMA RX and check the v3 pipeline before detach.
#[must_use]
pub(crate) fn wdma_rx_reset(d: &Device<'_>) -> bool {
    Wdma::Rx.reset(d).confirmed()
}

/// Called on detach with a live WO. Even a full command ring must not
/// skip the CPU reset. Keep a failed DMA stop visible to the caller.
#[must_use]
pub(crate) fn wo_reset(d: &Device<'_>) -> bool {
    let mut idle = Wdma::Tx.reset(d).confirmed();
    idle &= reset(d, MTK_WED_RESET_WED);
    if change_state(d, WoState::Disable).is_err()
        || !d.poll(
            WO_STATUS,
            u32::MAX,
            WO_DISABLE_DONE,
            WO_DISABLE_DELAY_US,
            WO_DISABLE_TIMEOUT_US,
        )
    {
        d.warn(c"failed to disable wed-wo");
    }
    d.wo_stop_cpu() && idle
}

fn reset_tx_dma(d: &Device<'_>) -> bool {
    d.clear(MTK_WED_GLO_CFG, MTK_WED_GLO_CFG_TX_DMA_EN);
    if poll_busy(d, MTK_WED_GLO_CFG, MTK_WED_GLO_CFG_TX_DMA_BUSY) {
        return reset(d, MTK_WED_RESET_WED_TX_DMA);
    }
    // mt7622 has four TX index bits. mt7986 / mt7988 have two.
    let tx_mask = if d.version() == 1 { 0xf } else { 0x3 };
    reset_index(d, MTK_WED_RESET_IDX, tx_mask);
    true
}

fn reset_wdma_rx_driver(d: &Device<'_>) -> bool {
    let idle = Wdma::Rx.reset(d);
    let v3 = d.version() >= 3;
    if v3 {
        let cfg = d.read(MTK_WED_WDMA_GLO_CFG) | MTK_WED_WDMA_GLO_CFG_RX_DIS_FSM_AUTO_IDLE;
        d.write(MTK_WED_WDMA_GLO_CFG, cfg & !MTK_WED_WDMA_GLO_CFG_RX_DRV_EN);
    } else {
        d.clear(MTK_WED_WDMA_GLO_CFG, MTK_WED_WDMA_GLO_CFG_RX_DRV_EN);
    }
    if !idle.engine
        || poll_busy(d, MTK_WED_WDMA_GLO_CFG, MTK_WED_WDMA_GLO_CFG_RX_DRV_BUSY)
        || (v3 && poll_busy(d, MTK_WED_WDMA_RX_PREF_CFG, MTK_WED_WDMA_RX_PREF_BUSY))
    {
        // A WED driver reset cannot vouch for a still-busy WDMA engine.
        let agent = reset(d, MTK_WED_RESET_WDMA_INT_AGENT);
        let driver = reset(d, MTK_WED_RESET_WDMA_RX_DRV);
        return idle.confirmed() && agent && driver;
    }
    let mut ready = idle.confirmed();
    if v3 {
        d.clear(MTK_WED_WDMA_RX_PREF_CFG, MTK_WED_WDMA_RX_PREF_EN);
        ready &= !poll_busy(d, MTK_WED_WDMA_RX_PREF_CFG, MTK_WED_WDMA_RX_PREF_BUSY);
        d.clear(MTK_WED_WDMA_RX_PREF_CFG, MTK_WED_WDMA_RX_PREF_DDONE2_EN);
        d.write(MTK_WED_WDMA_RESET_IDX, MTK_WED_WDMA_RESET_IDX_RX_ALL);
    }
    reset_index(
        d,
        MTK_WED_WDMA_RESET_IDX,
        MTK_WED_WDMA_RESET_IDX_RX | MTK_WED_WDMA_RESET_IDX_DRV,
    );
    pulse(
        d,
        MTK_WED_WDMA_GLO_CFG,
        MTK_WED_WDMA_GLO_CFG_RST_INIT_COMPLETE,
    );
    ready
}

fn reset_tx_buffers(d: &Device<'_>) -> bool {
    d.clear(MTK_WED_CTRL, MTK_WED_CTRL_WED_TX_FREE_AGENT_EN);
    let (reg, mask) = if d.version() == 1 {
        (MTK_WED_TX_BM_INTF, MTK_WED_TX_BM_INTF_TKFIFO_FDEP)
    } else {
        (MTK_WED_TX_TKID_INTF, MTK_WED_TX_TKID_INTF_TKFIFO_FDEP)
    };
    // The chip sequence checks for 64 free tokens at most 100 times,
    // then always resets the agent and buffer manager in that order.
    for _ in 0..100 {
        if (d.read(reg) & mask) >> mask.trailing_zeros() == 64 {
            break;
        }
    }
    let agent = reset(d, MTK_WED_RESET_TX_FREE_AGENT);
    d.clear(MTK_WED_CTRL, MTK_WED_CTRL_WED_TX_BM_EN);
    reset(d, MTK_WED_RESET_TX_BM) && agent
}

fn reset_wpdma(d: &Device<'_>) -> bool {
    let tx_busy = poll_busy(d, MTK_WED_WPDMA_GLO_CFG, MTK_WED_WPDMA_GLO_CFG_TX_DRV_BUSY);
    d.clear(
        MTK_WED_WPDMA_GLO_CFG,
        MTK_WED_WPDMA_GLO_CFG_TX_DRV_EN | MTK_WED_WPDMA_GLO_CFG_RX_DRV_EN,
    );
    let busy = tx_busy || poll_busy(d, MTK_WED_WPDMA_GLO_CFG, MTK_WED_WPDMA_GLO_CFG_RX_DRV_BUSY);
    let mut ready = true;
    if busy {
        ready &= reset(d, MTK_WED_RESET_WPDMA_INT_AGENT);
        ready &= reset(d, MTK_WED_RESET_WPDMA_TX_DRV);
        ready &= reset(d, MTK_WED_RESET_WPDMA_RX_DRV);
        if d.version() >= 3 {
            d.write(MTK_WED_RX1_CTRL2, 0);
        }
    } else {
        reset_index(
            d,
            MTK_WED_WPDMA_RESET_IDX,
            MTK_WED_WPDMA_RESET_IDX_TX | MTK_WED_WPDMA_RESET_IDX_RX,
        );
    }
    d.set_init_done(false);
    if !busy && d.version() != 1 {
        reset_index(d, MTK_WED_RESET_IDX, MTK_WED_RESET_WPDMA_IDX_RX);
    }
    if d.version() >= 3 {
        d.clear(MTK_WED_CTRL, MTK_WED_CTRL_TX_AMSDU_EN);
        ready &= reset(d, MTK_WED_RESET_TX_AMSDU);
    }
    ready
}

fn reset_wpdma_rx_driver(d: &Device<'_>) -> bool {
    d.clear(MTK_WED_WPDMA_RX_D_GLO_CFG, MTK_WED_WPDMA_RX_D_RX_DRV_EN);
    let v3 = d.version() >= 3;
    if poll_busy(
        d,
        MTK_WED_WPDMA_RX_D_GLO_CFG,
        MTK_WED_WPDMA_RX_D_RX_DRV_BUSY,
    ) || (v3 && poll_busy(d, MTK_WED_WPDMA_RX_D_PREF_CFG, MTK_WED_WPDMA_RX_D_PREF_BUSY))
    {
        let agent = reset(d, MTK_WED_RESET_WPDMA_INT_AGENT);
        return reset(d, MTK_WED_RESET_WPDMA_RX_D_DRV) && agent;
    }
    let mut ready = true;
    if v3 {
        d.clear(MTK_WED_WPDMA_RX_D_PREF_CFG, MTK_WED_WPDMA_RX_D_PREF_EN);
        ready = !poll_busy(d, MTK_WED_WPDMA_RX_D_PREF_CFG, MTK_WED_WPDMA_RX_D_PREF_BUSY);
        d.write(
            MTK_WED_WPDMA_RX_D_RST_IDX,
            MTK_WED_WPDMA_RX_D_RST_DRV_IDX_ALL,
        );
    }
    d.write(
        MTK_WED_WPDMA_RX_D_RST_IDX,
        MTK_WED_WPDMA_RX_D_RST_CRX_IDX | MTK_WED_WPDMA_RX_D_RST_DRV_IDX,
    );
    pulse(
        d,
        MTK_WED_WPDMA_RX_D_GLO_CFG,
        MTK_WED_WPDMA_RX_D_RST_INIT_COMPLETE | MTK_WED_WPDMA_RX_D_FSM_RETURN_IDLE,
    );
    d.write(MTK_WED_WPDMA_RX_D_RST_IDX, 0);
    ready
}

fn reset_rx_queues(d: &Device<'_>) -> bool {
    let mut ready = true;
    d.clear(MTK_WED_CTRL, MTK_WED_CTRL_RX_RRO_QM_EN);
    if poll_busy(d, MTK_WED_CTRL, MTK_WED_CTRL_RX_RRO_QM_BUSY) {
        ready &= reset(d, MTK_WED_RESET_RX_RRO_QM);
    } else {
        d.set(
            MTK_WED_RROQM_RST_IDX,
            MTK_WED_RROQM_RST_IDX_MIOD | MTK_WED_RROQM_RST_IDX_FDBK,
        );
        d.write(MTK_WED_RROQM_RST_IDX, 0);
    }
    if d.hw_rro() {
        d.clear(MTK_WED_RRO_MSDU_PG_RING2_CFG, MTK_WED_RRO_MSDU_PG_DRV_EN);
        d.clear(MTK_WED_RRO_RX_D_CFG(2), MTK_WED_RRO_RX_D_DRV_EN);
        for (reg, clear) in [
            (MTK_WED_RRO_MSDU_PG_RING2_CFG, MTK_WED_RRO_MSDU_PG_DRV_CLR),
            (MTK_WED_RRO_RX_D_CFG(2), MTK_WED_RRO_RX_D_DRV_CLR),
        ] {
            d.write(reg, clear);
            ready &= !poll_busy(d, reg, clear);
        }
    }
    d.clear(MTK_WED_CTRL, MTK_WED_CTRL_RX_ROUTE_QM_EN);
    if poll_busy(d, MTK_WED_CTRL, MTK_WED_CTRL_RX_ROUTE_QM_BUSY) {
        ready &= reset(d, MTK_WED_RESET_RX_ROUTE_QM);
    } else if d.version() >= 3 {
        pulse(d, MTK_WED_RTQM_RST, 1);
        ready &= reset(d, MTK_WED_RESET_RX_ROUTE_QM);
    } else {
        d.set(MTK_WED_RTQM_GLO_CFG, MTK_WED_RTQM_Q_RST);
    }
    ready
}

fn reset_rx_dma(d: &Device<'_>) -> bool {
    let mut ready = Wdma::Tx.reset(d).confirmed();
    d.clear(MTK_WED_WDMA_GLO_CFG, MTK_WED_WDMA_GLO_CFG_TX_DRV_EN);
    let (reg, mask) = if d.version() >= 3 {
        (MTK_WED_WPDMA_STATUS, MTK_WED_WPDMA_STATUS_TX_DRV)
    } else {
        (MTK_WED_CTRL, MTK_WED_CTRL_WDMA_INT_AGENT_BUSY)
    };
    // The WDMA TX driver reset does not acknowledge the separate agent
    // (v2) or the sampled WPDMA status (v3).
    ready &= !poll_busy(d, reg, mask);
    ready &= reset(d, MTK_WED_RESET_WDMA_TX_DRV);

    // RX busy is sampled before RX disable (opposite to TX).
    let busy = poll_busy(d, MTK_WED_GLO_CFG, MTK_WED_GLO_CFG_RX_DMA_BUSY);
    d.clear(MTK_WED_GLO_CFG, MTK_WED_GLO_CFG_RX_DMA_EN);
    if busy {
        ready &= reset(d, MTK_WED_RESET_WED_RX_DMA);
    } else {
        // Only WED v2/v3 reach here. RX indices occupy bits 7:6 on both.
        d.set(MTK_WED_RESET_IDX, 0xc0);
        d.write(MTK_WED_RESET_IDX, 0);
    }
    d.clear(MTK_WED_CTRL, MTK_WED_CTRL_WED_RX_BM_EN);
    // RX_BM has its own acknowledged reset even on a busy timeout.
    let _ = poll_busy(d, MTK_WED_CTRL, MTK_WED_CTRL_WED_RX_BM_BUSY);
    ready &= reset(d, MTK_WED_RESET_RX_BM);
    if d.hw_rro() {
        d.clear(MTK_WED_CTRL, MTK_WED_CTRL_WED_RX_PG_BM_EN);
        ready &= !poll_busy(d, MTK_WED_CTRL, MTK_WED_CTRL_WED_RX_PG_BM_BUSY);
        pulse(d, MTK_WED_RESET, MTK_WED_RESET_RX_PG_BM);
    }
    ready
}

/// Reset all engines for mt76 SER. A failed stop does not short-circuit
/// shutdown of the remaining engines. Only confirmed quiescence transfers
/// descriptor ownership back to the CPU. The caller blocks restart on Err.
pub(crate) fn reset_dma(d: &Device<'_>) -> Result<(), i32> {
    d.set_running(false);
    let mut ready = reset_tx_dma(d);
    ready &= reset_wdma_rx_driver(d);
    ready &= reset_tx_buffers(d);
    ready &= reset_wpdma(d);
    if ready {
        // A full mt7915 restart can reach us without first calling stop().
        dma::reset_tx_rings(d);
    }
    if d.rx_capable() {
        change_state(d, WoState::SerReset)?;
        if d.hw_rro() {
            d.clear(MTK_WED_CTRL, MTK_WED_CTRL_WED_RX_IND_CMD_EN);
            ready &= !poll_busy(d, MTK_WED_RRO_RX_HW_STS, MTK_WED_RX_IND_CMD_BUSY);
            ready &= reset(d, MTK_WED_RESET_RRO_RX_TO_PG);
        }
        ready &= reset_wpdma_rx_driver(d);
        ready &= reset_rx_queues(d);
        ready &= reset_rx_dma(d);
        if ready {
            change_state(d, WoState::Enable)?;
            dma::reset_rx_rings(d);
            // Includes the v3 page pool. There must be exactly one release.
            dma::free_rx_buffer(d);
        }
    }
    if ready { Ok(()) } else { Err(ETIMEDOUT) }
}
