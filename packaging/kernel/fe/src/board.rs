// SPDX-License-Identifier: GPL-2.0-only
//! Read-only hardware identity and register addresses. The platform device
//! owns the mapped region. It is never treated as borrowed ordinary RAM.

use crate::Ptr;

pub(crate) const PORTS: u32 = 3;
pub(crate) const CLOCKS: u32 = 44;
pub(crate) const ETH_OVERHEAD: u32 = 18;

#[repr(C)]
pub(crate) struct Registers {
    pub tx_mask: u32,
    pub tx_status: u32,
    pub rx_ptr: u32,
    _pdma_rx_cursors: [u32; 2],
    pub pdma_global: u32,
    _pdma_reset: u32,
    pub pdma_delay: u32,
    pub rx_status: u32,
    pub rx_mask: u32,
    pub adma_debug: u32,
    pub pdma_group: u32,
    pub qtx: u32,
    _sched: u32,
    pub qrx_ptr: u32,
    _qrx_cursors: [u32; 2],
    pub page: u32,
    pub qdma_global: u32,
    _qdma_reset: u32,
    pub qdma_delay: u32,
    _flow_control: u32,
    pub qdma_group: u32,
    _tx: [u32; 10],
    pub gdm1: u32,
    pub to_ppe: [u32; 3],
    pub ppe_base: u32,
    pub wdma: [u32; 3],
    _pse_input: u32,
    pub pse_output: u32,
}

#[repr(C)]
pub(crate) struct Board {
    map: *const Registers,
    _analog: u32,
    caps: u64,
    pub clocks: u64,
    pub pinctrl: bool,
    pub offload: u8,
    _hash: u8,
    pub version: u8,
    pub ppes: u8,
    _entry_size: u16,
    _features: u64,
    _accounting: bool,
    _disable_pll: bool,
    _tx: [u32; 5],
    _rx_stride: u32,
    pub rx_done: u32,
    _rx: [u32; 4],
}

const _: () = {
    use core::mem::{offset_of, size_of};
    assert!(size_of::<Board>() == 96 && offset_of!(Board, rx_done) == 76);
    assert!(offset_of!(Board, caps) == 16 && offset_of!(Board, clocks) == 24);
    assert!(offset_of!(Board, pinctrl) == 32 && offset_of!(Board, ppes) == 36);
    assert!(size_of::<Registers>() == 172 && offset_of!(Registers, rx_status) == 32);
    assert!(offset_of!(Registers, qtx) == 48 && offset_of!(Registers, gdm1) == 132);
    assert!(offset_of!(Registers, wdma) == 152);
};

impl Board {
    pub fn sgmii(&self) -> bool { self.caps & (1 << 2) != 0 }
    pub fn esw(&self) -> bool { self.caps & (1 << 5) != 0 }
    pub fn infra(&self) -> bool { self.caps & (1 << 8) != 0 }
    pub fn shared_irq(&self) -> bool { self.caps & (1 << 11) != 0 }
    pub fn qdma(&self) -> bool { self.caps & (1 << 13) != 0 }
    pub fn legacy(&self) -> bool { self.caps & (1 << 14) != 0 }
    pub fn reset_ppe1(&self) -> bool { self.caps & (1 << 15) != 0 }
    pub fn reset_ppe2(&self) -> bool { self.caps & (1 << 16) != 0 }
    pub fn sram(&self) -> bool { self.caps & (1 << 18) != 0 }
    pub fn dma36(&self) -> bool { self.caps & (1 << 21) != 0 }
}

unsafe extern "C" {
    fn fe_os_soc(eth: Ptr) -> *const Board;
    pub(crate) fn fe_os_hw(dev: Ptr) -> Ptr;
    pub(crate) fn fe_os_mac(dev: Ptr) -> Ptr;
    pub(crate) fn fe_os_mtu(dev: Ptr) -> u32;
    fn fe_os_port(eth: Ptr, index: u32) -> Ptr;
    fn fe_os_ppe(eth: Ptr, index: u32) -> Ptr;
    fn mtk_r32(eth: Ptr, reg: u32) -> u32;
    fn mtk_w32(eth: Ptr, value: u32, reg: u32);
}

/// Callback-local handle. No mutable reference aliases the kernel or hardware.
pub(crate) struct Engine<'a> {
    pub raw: Ptr,
    pub soc: &'a Board,
    pub regs: &'a Registers,
    _private: (),
}

impl<'a> Engine<'a> {
    /// # Safety
    /// The caller holds a live, mapped platform instance for 'a. The static
    /// profile and register map must be the staged tables. The MMIO methods
    /// are private to the driver; callers must hold each register's lock.
    pub unsafe fn borrow(raw: Ptr) -> Self {
        // SAFETY: immutable through unbind; repr(C) checked by ops.c.
        unsafe {
            let soc = &*fe_os_soc(raw);
            Self { raw, soc, regs: &*soc.map, _private: () }
        }
    }

    pub fn read(&self, reg: u32) -> u32 {
        // SAFETY: only board-selected FE register offsets are passed internally.
        unsafe { mtk_r32(self.raw, reg) }
    }
    pub fn write(&self, reg: u32, value: u32) {
        // SAFETY: the live device owns this aligned MMIO register, not RAM.
        unsafe { mtk_w32(self.raw, value, reg) }
    }
    pub fn update(&self, reg: u32, clear: u32, set: u32) {
        self.write(reg, (self.read(reg) & !clear) | set);
    }
    pub fn ports(&self) -> impl Iterator<Item = (u32, Ptr)> + '_ {
        (0..PORTS).filter_map(|i| {
            // SAFETY: used under RTNL or in exclusive (un)bind, i < MTK_MAX_DEVS.
            let port = unsafe { fe_os_port(self.raw, i) };
            (!port.is_null()).then_some((i, port))
        })
    }
    pub fn ppes(&self) -> impl Iterator<Item = Ptr> + '_ {
        (0..PORTS).filter_map(|i| {
            // SAFETY: caller holds RTNL or exclusive probe, array length is 3.
            let ppe = unsafe { fe_os_ppe(self.raw, i) };
            (!ppe.is_null()).then_some(ppe)
        })
    }
}

#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mtk_m32(eth: Ptr, mask: u32, set: u32, reg: u32) -> u32 {
    // SAFETY: mtk_eth_path and FE link callbacks provide an aligned FE register.
    unsafe { Engine::borrow(eth) }.update(reg, mask, set);
    reg // caller ABI returns the address, not the updated value.
}
