// SPDX-License-Identifier: GPL-2.0-only
//! Versioned register views for the existing debugfs files.
#![forbid(unsafe_code)]

use super::{Bank, Dump, QUEUES, Queue};
use crate::regs::*;

impl Dump {
    pub(super) fn txinfo(&self) -> Result<(), i32> {
        self.header("WED TX");
        for (q, label) in QUEUES {
            let n = q as u32;
            self.wed("WED_TX_MIB", label, MTK_WED_TX_MIB(n))?;
            self.ring("WED_RING_TX", label, Bank::Wed(MTK_WED_RING_TX(n)))?;
        }
        self.section("WPDMA TX");
        for (q, label) in QUEUES {
            let n = q as u32;
            self.wed("WED_WPDMA_TX_MIB", label, MTK_WED_WPDMA_TX_MIB(n))?;
            self.ring(
                "WED_WPDMA_RING_TX",
                label,
                Bank::Wed(MTK_WED_WPDMA_RING_TX(n)),
            )?;
            self.wed(
                "WED_WPDMA_TX_COHERENT_MIB",
                label,
                MTK_WED_WPDMA_TX_COHERENT_MIB(n),
            )?;
        }
        self.section("WPDMA TX");
        self.ring("WPDMA_TX0", "", Bank::WifiTx(Queue::First))?;
        self.ring("WPDMA_TX1", "", Bank::WifiTx(Queue::Second))?;
        self.section("WED WDMA RX");
        for (q, label) in QUEUES {
            let n = q as u32;
            self.wed("WED_WDMA_RX_MIB", label, MTK_WED_WDMA_RX_MIB(n))?;
            self.ring(
                "WED_WDMA_RING_RX",
                label,
                Bank::Wed(MTK_WED_WDMA_RING_RX(n)),
            )?;
            self.wed("WED_WDMA_RX_THRES", label, MTK_WED_WDMA_RX_THRES(n))?;
            self.wed(
                "WED_WDMA_RX_RECYCLE_MIB",
                label,
                MTK_WED_WDMA_RX_RECYCLE_MIB(n),
            )?;
            self.wed(
                "WED_WDMA_RX_PROCESSED_MIB",
                label,
                MTK_WED_WDMA_RX_PROCESSED_MIB(n),
            )?;
        }
        self.section("WDMA RX");
        self.word("WDMA_GLO_CFG", "", "", self.wdma_global());
        for (q, label) in QUEUES {
            self.ring("WDMA_RING_RX", label, Bank::WdmaRx(q))?;
        }
        self.section("WED TX FREE");
        for (q, label) in QUEUES {
            let n = q as u32;
            self.wed("WED_RX_MIB", label, MTK_WED_RX_MIB(n))?;
            self.ring("WED_RING_RX", label, Bank::Wed(MTK_WED_RING_RX(n)))?;
            self.wed(
                "WED_WPDMA_RX_COHERENT_MIB",
                label,
                MTK_WED_WPDMA_RX_COHERENT_MIB(n),
            )?;
        }
        self.section("WED WPDMA TX FREE");
        for (q, label) in QUEUES {
            self.ring(
                "WED_WPDMA_RING_RX",
                label,
                Bank::Wed(MTK_WED_WPDMA_RING_RX(q as u32)),
            )?;
        }
        Ok(())
    }

    pub(super) fn rxinfo(&self) -> Result<(), i32> {
        self.header("WPDMA RX");
        self.ring("WPDMA_RX0", "", Bank::WifiRx(Queue::First))?;
        self.ring("WPDMA_RX1", "", Bank::WifiRx(Queue::Second))?;
        self.section("WPDMA RX");
        for (q, label) in QUEUES {
            let n = q as u32;
            self.wed("WED_WPDMA_RX_D_MIB", label, MTK_WED_WPDMA_RX_D_MIB(n))?;
            self.ring(
                "WED_WPDMA_RING_RX_DATA",
                label,
                Bank::Wed(MTK_WED_WPDMA_RING_RX_DATA(n)),
            )?;
            self.wed(
                "WED_WPDMA_RX_D_PROCESSED_MIB",
                label,
                MTK_WED_WPDMA_RX_D_PROCESSED_MIB(n),
            )?;
        }
        self.wed(
            "WED_WPDMA_RX_D_COHERENT_MIB",
            "",
            MTK_WED_WPDMA_RX_D_COHERENT_MIB,
        )?;
        self.section("WED RX");
        for (q, label) in QUEUES {
            self.ring(
                "WED_RING_RX_DATA",
                label,
                Bank::Wed(MTK_WED_RING_RX_DATA(q as u32)),
            )?;
        }
        self.section("WED WO RRO");
        self.ring("WED_RRO_MIOD", "", Bank::Wed(MTK_WED_RROQM_MIOD_CTRL0))?;
        self.words(&[
            ("WED_RROQM_MID_MIB", MTK_WED_RROQM_MID_MIB),
            ("WED_RROQM_MOD_MIB", MTK_WED_RROQM_MOD_MIB),
            ("WED_RROQM_MOD_COHERENT_MIB", MTK_WED_RROQM_MOD_COHERENT_MIB),
        ])?;
        self.ring("WED_RRO_FDBK", "", Bank::Wed(MTK_WED_RROQM_FDBK_CTRL0))?;
        self.words(&[
            ("WED_RROQM_FDBK_IND_MIB", MTK_WED_RROQM_FDBK_IND_MIB),
            ("WED_RROQM_FDBK_ENQ_MIB", MTK_WED_RROQM_FDBK_ENQ_MIB),
            ("WED_RROQM_FDBK_ANC_MIB", MTK_WED_RROQM_FDBK_ANC_MIB),
            ("WED_RROQM_FDBK_ANC2H_MIB", MTK_WED_RROQM_FDBK_ANC2H_MIB),
        ])?;
        self.section("WED WDMA TX");
        self.wed("WED_WDMA_TX_MIB", "", MTK_WED_WDMA_TX_MIB)?;
        self.ring("WED_WDMA_RING_TX", "", Bank::Wed(MTK_WED_WDMA_RING_TX))?;
        self.section("WDMA TX");
        self.word("WDMA_GLO_CFG", "", "", self.wdma_global());
        for (q, label) in QUEUES {
            self.ring("WDMA_RING_TX", label, Bank::WdmaTx(q))?;
        }
        self.section("WED RX BM");
        self.words(&[
            ("WED_RX_BM_BASE", MTK_WED_RX_BM_BASE),
            ("WED_RX_BM_RX_DMAD", MTK_WED_RX_BM_RX_DMAD),
            ("WED_RX_BM_PTR", MTK_WED_RX_BM_PTR),
            ("WED_RX_BM_TKID_MIB", MTK_WED_RX_BM_TKID_MIB),
            ("WED_RX_BM_BLEN", MTK_WED_RX_BM_BLEN),
            ("WED_RX_BM_STS", MTK_WED_RX_BM_STS),
            ("WED_RX_BM_INTF2", MTK_WED_RX_BM_INTF2),
            ("WED_RX_BM_INTF", MTK_WED_RX_BM_INTF),
            ("WED_RX_BM_ERR_STS", MTK_WED_RX_BM_ERR_STS),
        ])?;
        // The version-specific part starts a fresh table, without a blank line.
        if self.version() == 2 {
            self.header("WED Route QM");
            for (q, label) in QUEUES {
                let n = q as u32;
                self.wed("WED_RTQM_R2H_MIB", label, MTK_WED_RTQM_R2H_MIB(n))?;
                self.wed("WED_RTQM_R2Q_MIB", label, MTK_WED_RTQM_R2Q_MIB(n))?;
                self.wed("WED_RTQM_Q2H_MIB", label, MTK_WED_RTQM_Q2H_MIB(n))?;
            }
            self.words(&[
                ("WED_RTQM_Q2N_MIB", MTK_WED_RTQM_Q2N_MIB),
                ("WED_RTQM_Q2B_MIB", MTK_WED_RTQM_Q2B_MIB),
                ("WED_RTQM_PFDBK_MIB", MTK_WED_RTQM_PFDBK_MIB),
            ])
        } else {
            self.rxinfo_v3()
        }
    }

    fn rxinfo_v3(&self) -> Result<(), i32> {
        self.header("WED RX RRO DATA");
        for (q, label) in QUEUES {
            self.ring(
                "WED_RRO_RX_D_RX",
                label,
                Bank::Wed(MTK_WED_RRO_RX_D_RX(q as u32)),
            )?;
        }
        self.section("WED RX MSDU PAGE");
        for (n, label) in [(0, "(0)"), (1, "(1)"), (2, "(2)")] {
            self.ring(
                "WED_RRO_MSDU_PG_CTRL0",
                label,
                Bank::Wed(MTK_WED_RRO_MSDU_PG_CTRL0(n)),
            )?;
        }
        // Field names in 6.12.112 label entire registers, including reserved bits.
        self.section("WED RX IND CMD");
        self.words(&[
            ("WED_IND_CMD_RX_CTRL1", MTK_WED_IND_CMD_RX_CTRL1),
            ("WED_IND_CMD_MAX_CNT", MTK_WED_IND_CMD_RX_CTRL2),
            ("WED_IND_CMD_PROC_IDX", MTK_WED_IND_CMD_RX_CTRL0),
            ("RRO_IND_CMD_DMA_IDX", MTK_RRO_IND_CMD_SIGNATURE),
            ("WED_IND_CMD_MAGIC_CNT", MTK_WED_IND_CMD_RX_CTRL0),
            ("RRO_IND_CMD_MAGIC_CNT", MTK_RRO_IND_CMD_SIGNATURE),
            ("WED_IND_CMD_PREFETCH_FREE_CNT", MTK_WED_IND_CMD_RX_CTRL0),
            ("WED_RRO_CFG1_PARTICL_SE_ID", MTK_WED_RRO_CFG1),
        ])?;
        self.section("WED ADDR ELEM");
        self.words(&[
            ("WED_ADDR_ELEM_CFG0", MTK_WED_ADDR_ELEM_CFG0),
            ("WED_ADDR_ELEM_PREFETCH_FREE_CNT", MTK_WED_ADDR_ELEM_CFG1),
        ])?;
        self.section("WED Route QM");
        self.words(&[
            ("WED_RTQM_ENQ_I2Q_DMAD_CNT", MTK_WED_RTQM_ENQ_I2Q_DMAD_CNT),
            ("WED_RTQM_ENQ_I2N_DMAD_CNT", MTK_WED_RTQM_ENQ_I2N_DMAD_CNT),
            ("WED_RTQM_ENQ_I2Q_PKT_CNT", MTK_WED_RTQM_ENQ_I2Q_PKT_CNT),
            ("WED_RTQM_ENQ_I2N_PKT_CNT", MTK_WED_RTQM_ENQ_I2N_PKT_CNT),
            (
                "WED_RTQM_ENQ_USED_ENTRY_CNT",
                MTK_WED_RTQM_ENQ_USED_ENTRY_CNT,
            ),
            ("WED_RTQM_ENQ_ERR_CNT", MTK_WED_RTQM_ENQ_ERR_CNT),
            ("WED_RTQM_DEQ_DMAD_CNT", MTK_WED_RTQM_DEQ_DMAD_CNT),
            ("WED_RTQM_DEQ_Q2I_DMAD_CNT", MTK_WED_RTQM_DEQ_Q2I_DMAD_CNT),
            ("WED_RTQM_DEQ_PKT_CNT", MTK_WED_RTQM_DEQ_PKT_CNT),
            ("WED_RTQM_DEQ_Q2I_PKT_CNT", MTK_WED_RTQM_DEQ_Q2I_PKT_CNT),
            (
                "WED_RTQM_DEQ_USED_PFDBK_CNT",
                MTK_WED_RTQM_DEQ_USED_PFDBK_CNT,
            ),
            ("WED_RTQM_DEQ_ERR_CNT", MTK_WED_RTQM_DEQ_ERR_CNT),
        ])
    }

    pub(super) fn amsdu(&self) -> Result<(), i32> {
        // The wire spelling of the headings is AMDSU.
        self.header("WED AMDSU INFO");
        self.wed("WED_MON_AMSDU_FIFO_DMAD", "", MTK_WED_MON_AMSDU_FIFO_DMAD)?;
        for (n, label) in INDICES.iter().copied().take(9).enumerate() {
            let n = n as u32;
            self.text("\n======== WED AMDSU ENG");
            self.number(c"", u64::from(n));
            self.text(" INFO:\n");
            self.wed(
                "WED_MON_AMSDU_ENG_DMAD",
                label,
                MTK_WED_MON_AMSDU_ENG_DMAD(n),
            )?;
            self.wed(
                "WED_MON_AMSDU_ENG_QFPL",
                label,
                MTK_WED_MON_AMSDU_ENG_QFPL(n),
            )?;
            self.wed(
                "WED_MON_AMSDU_ENG_QENI",
                label,
                MTK_WED_MON_AMSDU_ENG_QENI(n),
            )?;
            self.wed(
                "WED_MON_AMSDU_ENG_QENO",
                label,
                MTK_WED_MON_AMSDU_ENG_QENO(n),
            )?;
            self.wed(
                "WED_MON_AMSDU_ENG_MERG",
                label,
                MTK_WED_MON_AMSDU_ENG_MERG(n),
            )?;
            let cnt8 = MTK_WED_MON_AMSDU_ENG_CNT8(n);
            let cnt9 = MTK_WED_MON_AMSDU_ENG_CNT9(n);
            self.words(&[
                ("WED_AMSDU_ENG_MAX_PL_CNT", cnt8),
                ("WED_AMSDU_ENG_MAX_QGPP_CNT", cnt8),
                ("WED_AMSDU_ENG_CUR_ENTRY", cnt9),
                ("WED_AMSDU_ENG_MAX_BUF_MERGED", cnt9),
                ("WED_AMSDU_ENG_MAX_MSDU_MERGED", cnt9),
            ])?;
        }
        self.section("WED QMEM INFO");
        self.qmem("CNT", MTK_WED_MON_AMSDU_QMEM_CNT(0))?;
        self.section("WED QMEM HEAD INFO");
        self.qmem("HEAD", MTK_WED_MON_AMSDU_QMEM_PTR(0))?;
        self.section("WED QMEM TAIL INFO");
        self.qmem("TAIL", MTK_WED_MON_AMSDU_QMEM_PTR(5))?;
        self.section("WED HIFTXD MSDU INFO");
        for (n, label) in INDICES.iter().copied().enumerate().skip(1) {
            self.wed(
                "WED_MON_AMSDU_HIFTXD_FETCH_MSDU",
                label,
                MTK_WED_MON_AMSDU_HIFTXD_FETCH_MSDU(n as u32),
            )?;
        }
        Ok(())
    }

    fn qmem(&self, field: &str, base: u32) -> Result<(), i32> {
        self.wed("WED_AMSDU_QMEM_FQ_", field, base)?;
        self.wed("WED_AMSDU_QMEM_SP_Q", field, base)?;
        for (n, tid) in ["0_Q", "1_Q", "2_Q", "3_Q", "4_Q", "5_Q", "6_Q", "7_Q"]
            .iter()
            .copied()
            .enumerate()
        {
            let reg = base + (1 + n as u32 / 2) * 4;
            self.word("WED_AMSDU_QMEM_TID", tid, field, self.read(reg)?);
        }
        Ok(())
    }

    pub(super) fn rtqm(&self) -> Result<(), i32> {
        // The seven contiguous words of each ingress block are DMAD totals
        // and two sub-counts, the analogous packet counters, then drops.
        const INGRESS: [(&str, &str, u32); 4] = [
            (
                "WED Route QM IGRS0(N2H + Recycle)",
                "WED_RTQM_IGRS0",
                MTK_WED_RTQM_IGRS0_I2HW_DMAD_CNT,
            ),
            (
                "WED Route QM IGRS1(Legacy)",
                "WED_RTQM_IGRS1",
                MTK_WED_RTQM_IGRS1_I2HW_DMAD_CNT,
            ),
            (
                "WED Route QM IGRS2(RRO3.0)",
                "WED_RTQM_IGRS2",
                MTK_WED_RTQM_IGRS2_I2HW_DMAD_CNT,
            ),
            (
                "WED Route QM IGRS3(DEBUG)",
                "WED_RTQM_IGRS3",
                MTK_WED_RTQM_IGRS3_I2HW_DMAD_CNT,
            ),
        ];
        for (i, &(title, label, base)) in INGRESS.iter().enumerate() {
            if i == 0 {
                self.header(title);
            } else {
                self.section(title);
            }
            // The original first reports ingress 2 under DEBUG, and reads
            // packet counter 0 twice for ingress 0. Preserve both repetitions.
            let (_, first, addr) = if i == 3 {
                INGRESS[2]
            } else {
                (title, label, base)
            };
            self.wed(first, "_I2HW_DMAD_CNT", addr)?;
            self.wed(label, "_I2H_DMAD_CNT(0)", base + 4)?;
            self.wed(label, "_I2H_DMAD_CNT(1)", base + 8)?;
            self.wed(label, "_I2HW_PKT_CNT", base + 12)?;
            self.wed(label, "_I2H_PKT_CNT(0)", base + 16)?;
            if i == 0 {
                self.wed(label, "_I2H_PKT_CNT(0)", base + 16)?;
            } else {
                self.wed(label, "_I2H_PKT_CNT(1)", base + 20)?;
            }
            self.wed(label, "_FDROP_CNT", base + 24)?;
        }
        Ok(())
    }

    pub(super) fn rro(&self) -> Result<(), i32> {
        self.header("RRO/IND CMD CNT");
        for (n, label) in INDICES.iter().copied().enumerate().skip(1).take(8) {
            self.wed(
                "WED_RX_IND_CMD_CNT",
                label,
                MTK_WED_RX_IND_CMD_CNT(n as u32),
            )?;
        }
        self.words(&[
            ("WED_IND_CMD_MAGIC_CNT_FAIL_CNT", MTK_WED_RX_IND_CMD_CNT(9)),
            ("WED_RX_ADDR_ELEM_CNT(0)", MTK_WED_RX_ADDR_ELEM_CNT(0)),
            ("WED_ADDR_ELEM_SIG_FAIL_CNT", MTK_WED_RX_ADDR_ELEM_CNT(1)),
        ])?;
        for (n, label) in INDICES.iter().copied().enumerate().skip(1).take(5) {
            self.wed(
                "WED_RX_MSDU_PG_CNT",
                label,
                MTK_WED_RX_MSDU_PG_CNT(n as u32),
            )?;
        }
        self.wed("WED_PN_CHK_FAIL_CNT", "", MTK_WED_RX_PN_CHK_CNT)
    }
}

const INDICES: [&str; 14] = [
    "(0)", "(1)", "(2)", "(3)", "(4)", "(5)", "(6)", "(7)", "(8)", "(9)", "(10)", "(11)", "(12)",
    "(13)",
];
