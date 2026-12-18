// SPDX-License-Identifier: GPL-2.0-only
//! W1C status, external interrupt filtering and WDMA interrupt routing.

use crate::{Device, field, regs::*};

const V3_ERRORS: u32 = MTK_WED_EXT_INT_STATUS_RX_DRV_COHERENT | MTK_WED_EXT_INT_STATUS_TKID_WO_PYLD;

fn active_errors(d: &Device<'_>, mask: u32) -> u32 {
    if mask & MTK_WED_EXT_INT_STATUS_TKID_WO_PYLD != 0 && d.flows() == 0 {
        mask & !MTK_WED_EXT_INT_STATUS_TKID_WO_PYLD
    } else {
        mask
    }
}

fn external_mask(d: &Device<'_>) -> u32 {
    match d.version() {
        1 => MTK_WED_EXT_INT_STATUS_ERROR_MASK | MTK_WED_EXT_INT_STATUS_TX_DRV_R_RESP_ERR,
        2 => {
            MTK_WED_EXT_INT_STATUS_ERROR_MASK
                | MTK_WED_EXT_INT_STATUS_RX_FBUF_LO_TH
                | MTK_WED_EXT_INT_STATUS_RX_FBUF_HI_TH
                | MTK_WED_EXT_INT_STATUS_RX_DRV_COHERENT
                | MTK_WED_EXT_INT_STATUS_TX_DMA_W_RESP_ERR
        }
        _ => V3_ERRORS,
    }
}

pub(crate) fn set_ext_int(d: &Device<'_>, enabled: bool) {
    // The top half masks all interrupts, without needing the version or flows.
    let mask = if enabled {
        active_errors(d, external_mask(d))
    } else {
        0
    };
    d.write(MTK_WED_EXT_INT_MASK, mask);
    // Flush the posted write before changing INT_MASK or returning to mt76.
    d.read(MTK_WED_EXT_INT_MASK);
}

pub(crate) fn irq_set_mask(d: &Device<'_>, mask: u32) {
    set_ext_int(d, mask != 0);
    d.write(MTK_WED_INT_MASK, mask);
}

pub(crate) fn irq_get(d: &Device<'_>, mask: u32) -> u32 {
    let ext = d.read(MTK_WED_EXT_INT_STATUS);
    // All sampled external causes are acknowledged, even those filtered from
    // diagnostics. Normal causes outside mt76's requested mask stay pending.
    d.write(MTK_WED_EXT_INT_STATUS, ext);
    if ext != 0 {
        let report = if d.version() >= 3 {
            V3_ERRORS
        } else {
            MTK_WED_EXT_INT_STATUS_ERROR_MASK
        };
        let errors = active_errors(d, ext & report);
        if errors != 0 {
            d.irq_error(errors);
        }
    }
    let pending = d.read(MTK_WED_INT_STATUS) & mask;
    d.write(MTK_WED_INT_STATUS, pending);
    pending
}

pub(super) fn configure(d: &Device<'_>, mask: u32) {
    let mut wdma = field(MTK_WDMA_INT_MASK_RX_DONE, 0b11);
    d.set(
        MTK_WED_CTRL,
        MTK_WED_CTRL_WDMA_INT_AGENT_EN
            | MTK_WED_CTRL_WPDMA_INT_AGENT_EN
            | MTK_WED_CTRL_WED_TX_BM_EN
            | MTK_WED_CTRL_WED_TX_FREE_AGENT_EN,
    );

    if d.version() == 1 {
        d.write(MTK_WED_PCIE_INT_TRIGGER, MTK_WED_PCIE_INT_TRIGGER_STATUS);
        d.write(
            MTK_WED_WPDMA_INT_TRIGGER,
            MTK_WED_WPDMA_INT_TRIGGER_RX_DONE | MTK_WED_WPDMA_INT_TRIGGER_TX_DONE,
        );
        d.clear(MTK_WED_WDMA_INT_CTRL, wdma);
    } else {
        if d.version() >= 3 {
            d.set(MTK_WED_CTRL, MTK_WED_CTRL_TX_TKID_ALI_EN);
        }
        d.write(
            MTK_WED_WPDMA_INT_CTRL_TX,
            MTK_WED_WPDMA_INT_CTRL_TX0_DONE_EN
                | MTK_WED_WPDMA_INT_CTRL_TX0_DONE_CLR
                | MTK_WED_WPDMA_INT_CTRL_TX1_DONE_EN
                | MTK_WED_WPDMA_INT_CTRL_TX1_DONE_CLR
                | field(MTK_WED_WPDMA_INT_CTRL_TX0_DONE_TRIG, d.tx_irq0())
                | field(MTK_WED_WPDMA_INT_CTRL_TX1_DONE_TRIG, d.tx_irq1()),
        );
        d.write(
            MTK_WED_WPDMA_INT_CTRL_TX_FREE,
            MTK_WED_WPDMA_INT_CTRL_TX_FREE_DONE_EN
                | MTK_WED_WPDMA_INT_CTRL_TX_FREE_DONE_CLR
                | field(MTK_WED_WPDMA_INT_CTRL_TX_FREE_DONE_TRIG, d.txfree_irq()),
        );
        if d.rx_capable() {
            d.write(
                MTK_WED_WPDMA_INT_CTRL_RX,
                MTK_WED_WPDMA_INT_CTRL_RX0_EN
                    | MTK_WED_WPDMA_INT_CTRL_RX0_CLR
                    | MTK_WED_WPDMA_INT_CTRL_RX1_EN
                    | MTK_WED_WPDMA_INT_CTRL_RX1_CLR
                    | field(MTK_WED_WPDMA_INT_CTRL_RX0_DONE_TRIG, d.rx_irq0())
                    | field(MTK_WED_WPDMA_INT_CTRL_RX1_DONE_TRIG, d.rx_irq1()),
            );
            wdma |= field(MTK_WDMA_INT_MASK_TX_DONE, 0b11);
        }
        d.write(MTK_WED_WDMA_INT_CLR, wdma);
        // Attach binds wdma_idx to the immutable hardware index.
        d.set(
            MTK_WED_WDMA_INT_CTRL,
            field(MTK_WED_WDMA_INT_CTRL_POLL_SRC_SEL, d.index()),
        );
    }
    d.write(MTK_WED_WDMA_INT_TRIGGER, wdma);
    d.wdma_write(MTK_WDMA_INT_MASK, wdma);
    d.wdma_write(MTK_WDMA_INT_GRP2, wdma);
    d.write(MTK_WED_WPDMA_INT_MASK, mask);
    d.write(MTK_WED_INT_MASK, mask);
}
