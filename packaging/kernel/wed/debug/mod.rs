// SPDX-License-Identifier: GPL-2.0-only
//! Linux debugfs views of MediaTek WED. Register labels, order and repeated
//! reads follow the 6.12.112 debugfs ABI by Felix Fietkau. Reading a register
//! can change its value, so even two fields at the same address read twice.

mod platform;
mod views;

use crate::regs::*;
use platform::{Dump, Ring};

#[derive(Clone, Copy)]
enum Queue {
    First,
    Second,
}

const QUEUES: [(Queue, &str); 2] = [(Queue::First, "(0)"), (Queue::Second, "(1)")];

#[derive(Clone, Copy)]
enum Bank {
    Wed(u32),
    WdmaTx(Queue),
    WdmaRx(Queue),
    WifiTx(Queue),
    WifiRx(Queue),
}

#[derive(Clone, Copy)]
#[repr(u32)]
enum Column {
    Base = MTK_WED_RING_OFS_BASE,
    Count = MTK_WED_RING_OFS_COUNT,
    Cpu = MTK_WED_RING_OFS_CPU_IDX,
    Dma = MTK_WED_RING_OFS_DMA_IDX,
}

impl Dump {
    // Keep the common formatters out of line. LLVM otherwise duplicates them
    // across the different versioned debugfs files.
    #[inline(never)]
    fn header(&self, title: &str) {
        self.text("======== ");
        self.text(title);
        self.text(":\n");
    }

    #[inline(never)]
    fn section(&self, title: &str) {
        self.text("\n");
        self.header(title);
    }

    // The original uses "%-32s %08x\n". Assemble the label directly in the
    // seq_file so ring suffixes and indexed labels need no local buffer.
    #[inline(never)]
    fn word(&self, name: &str, index: &str, suffix: &str, val: u32) {
        self.text(name);
        if !index.is_empty() {
            self.text(index);
        }
        if !suffix.is_empty() {
            self.text(suffix);
        }
        let width = name.len() + index.len() + suffix.len();
        self.hex(32usize.saturating_sub(width) as u32, val);
    }

    #[inline(never)]
    fn wed(&self, name: &str, index: &str, offset: u32) -> Result<(), i32> {
        self.word(name, index, "", self.read(offset)?);
        Ok(())
    }

    fn words(&self, regs: &[(&str, u32)]) -> Result<(), i32> {
        for &(name, offset) in regs {
            self.wed(name, "", offset)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn ring(&self, name: &str, index: &str, bank: Bank) -> Result<(), i32> {
        for &(suffix, col) in &[
            (" BASE", Column::Base),
            (" CNT", Column::Count),
            (" CIDX", Column::Cpu),
            (" DIDX", Column::Dma),
        ] {
            self.word(name, index, suffix, self.ring_word(bank, col)?);
        }
        Ok(())
    }

    #[inline(never)]
    fn metric(&self, key: &str, val: u32) {
        self.text(key);
        self.number(c" ", u64::from(val));
        self.text("\n");
    }

    #[inline(never)]
    fn geometry(&self, key: &str, ring: &Ring) {
        self.text(key);
        self.metric("_slots", ring.slots);
        self.text(key);
        self.text("_desc_bytes");
        self.number(c" ", u64::from(ring.slots) * u64::from(ring.stride));
        self.text("\n");
    }

    // Capacity is distinct from the programmed DMA count (e.g. a parked
    // WDMA queue) and from allocator accounting. Never walk live DMA memory.
    fn memory(&self) -> Result<(), i32> {
        let c = self.capacity();
        self.metric("running", c.running);
        self.metric("tx_token_start", c.tx_token_start);
        self.metric("tx_tokens", c.tx_tokens);
        self.metric("rx_init_tail", c.rx_init_tail);
        self.metric("rx_packet_bytes", c.rx_packet_bytes);
        self.metric("wo_tx_mapped", c.wo_tx_mapped);
        self.metric("wo_tx_peak", c.wo_tx_peak);
        self.geometry("tx_bm", &c.tx_bm);
        self.geometry("rx_bm", &c.rx_bm);
        self.geometry("rro_bm", &c.rro_bm);
        self.geometry("rro", &c.rro);
        self.geometry("tx0", &c.tx[0]);
        self.geometry("tx1", &c.tx[1]);
        self.geometry("rx0", &c.rx[0]);
        self.geometry("rx1", &c.rx[1]);
        self.geometry("wdma_tx0", &c.wdma_tx[0]);
        self.geometry("wdma_tx1", &c.wdma_tx[1]);
        self.geometry("wdma_rx0", &c.wdma_rx[0]);
        self.geometry("wdma_rx1", &c.wdma_rx[1]);

        // Sample the same FIFO level the reset path polls. It is not a count
        // of all in-flight tokens. Avoid extra MMIO on a stopped engine.
        if c.running != 0 {
            let (reg, mask) = if self.version() == 1 {
                (MTK_WED_TX_BM_INTF, MTK_WED_TX_BM_INTF_TKFIFO_FDEP)
            } else {
                (MTK_WED_TX_TKID_INTF, MTK_WED_TX_TKID_INTF_TKFIFO_FDEP)
            };
            let depth = (self.read(reg)? & mask) >> mask.trailing_zeros();
            self.metric("tx_token_fifo_depth", depth);
            if c.rx_bm.slots != 0 && self.version() != 1 {
                let ptr = self.read(MTK_WED_RX_BM_PTR)?;
                self.metric("rx_bm_head", ptr >> 16);
                self.metric("rx_bm_tail", ptr & MTK_WED_RX_BM_PTR_TAIL);
            }
        }
        Ok(())
    }
}
