// SPDX-License-Identifier: GPL-2.0-only
//! Register sequencing and lifetime transitions. Slow waits are outside
//! the bottom-half lock. The only serial MIB reader runs under that lock.
#![forbid(unsafe_code)]
use crate::flow::Slot;
use crate::platform::{Device, Hw};
use crate::wire::Soc;
use crate::{EINVAL, ENTRIES, ETIMEDOUT, Result};

#[repr(u32)]
#[derive(Clone, Copy)]
pub enum Reg {
    Global = 0x200,
    Flow = 0x204,
    Protocol = 0x208,
    Table = 0x21c,
    Base = 0x220,
    Rate = 0x228,
    Limit0 = 0x22c,
    Limit1 = 0x230,
    Keep = 0x234,
    UnboundAge = 0x238,
    Age0 = 0x23c,
    Age1 = 0x240,
    Cpu = 0x248,
    Cpu1 = 0x24c,
    Mtu0 = 0x30c,
    Mtu1 = 0x310,
    Cache = 0x320,
    Mib = 0x334,
    MibBase = 0x338,
    Control = 0x33c,
    R0 = 0x340,
    R1 = 0x344,
    R2 = 0x348,
    R3 = 0x34c,
    MibCache = 0x350,
    Sideband = 0x374,
}
use Reg::*;
const AGE: u32 = 0x1f << 7; // non-L4, unbound, TCP, UDP, FIN
const SCAN: u32 = 3 << 16;
const KEEP: u32 = 3 << 12;
const NON_TCP_KEEP: u32 = 255 << 16;
const SERIAL_GO: u32 = 1 << 16;
const MIB_RD_CLEAR: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Down = 0,
    Running,
    Quiescing,
    Stuck,
    Removed,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Counters {
    pub bytes: u64,
    pub packets: u64,
}
impl Counters {
    pub fn add(&mut self, other: Self) {
        self.bytes = self.bytes.wrapping_add(other.bytes);
        self.packets = self.packets.wrapping_add(other.packets);
    }
    pub fn decode(s: Soc, lo: u32, mid: u32, high: u32, last: u32) -> Self {
        if s.version >= 3 {
            Self {
                bytes: (u64::from(mid) << 32) | u64::from(lo),
                packets: (u64::from(last) << 32) | u64::from(high),
            }
        } else {
            Self {
                bytes: (u64::from(mid & 65535) << 32) | u64::from(lo),
                packets: (u64::from(high & 0x00ff_ffff) << 16) | u64::from(mid >> 16),
            }
        }
    }
}

/// A timed-out read can still complete. Do not start a later read over
/// it or attribute its destructive result to another owner.
#[derive(Default)]
#[repr(u8)]
pub enum Serial {
    #[default]
    Idle = 0,
    Drain,
    Pending(Slot),
}
impl Serial {
    pub fn pending(&self) -> bool {
        !matches!(self, Self::Idle)
    }
    pub fn cancel(&mut self, slot: Slot) {
        if matches!(self, Self::Pending(s) if *s == slot) {
            *self = Self::Drain;
        }
    }
    pub fn finish(&mut self, hw: &Hw<'_>) -> Result<Option<(Slot, Counters)>> {
        if !self.pending() {
            return Ok(None);
        }
        if hw.read(Control) & SERIAL_GO != 0 {
            return Err(ETIMEDOUT);
        }
        Ok(match core::mem::take(self) {
            Self::Pending(old) => Some((old, Self::result(hw))),
            _ => None,
        })
    }
    pub fn read(&mut self, hw: &Hw<'_>, slot: Slot, track: bool) -> Result<Counters> {
        let soc = hw.soc();
        if soc.accounting == 0 {
            return Ok(Counters::default());
        }
        if self.pending() {
            return Err(ETIMEDOUT);
        }
        let read_words = if !track {
            0
        } else if soc.version == 3 {
            4
        } else {
            3
        };
        match hw.mib(slot, read_words) {
            Ok(w) if track => Ok(Counters::decode(soc, w[0], w[1], w[2], w[3])),
            Ok(_) => Ok(Counters::default()),
            Err(err) => {
                *self = if track {
                    Self::Pending(slot)
                } else {
                    Self::Drain
                };
                Err(err)
            }
        }
    }
    fn result(hw: &Hw<'_>) -> Counters {
        let lo = hw.read(R0);
        let mid = hw.read(R1);
        let hi = hw.read(R2);
        let last = if hw.soc().version == 3 {
            hw.read(R3)
        } else {
            0
        };
        Counters::decode(hw.soc(), lo, mid, hi, last)
    }
}

impl Hw<'_> {
    fn modify(&self, reg: Reg, mask: u32, value: u32) {
        self.write(reg, (self.read(reg) & !mask) | value);
    }
    pub fn flush(&self) {
        self.flush_cache();
    }
    fn cache(&self, enabled: bool) {
        self.flush();
        self.modify(Cache, 1, u32::from(enabled));
    }
    pub fn mtu(&self, mtu: i32) {
        // Includes Ethernet header; DSA/PPPoE and up to three VLAN tags.
        let base = (mtu as u32).wrapping_add(14);
        let pair = |a: u32| (a & 0x3fff) | ((a.wrapping_add(4) & 0x3fff) << 16);
        self.write(Mtu0, pair(base));
        self.write(Mtu1, pair(base.wrapping_add(8)));
    }
}

pub fn start(dev: &mut Device<'_>) -> Result<()> {
    let hw = dev.hw();
    let (old, pending) = dev.with(|l| l.quiesce().map(|old| (old, l.state.serial.pending())))?;
    if old != Phase::Down || pending {
        // A stop timeout isn't permission to zero active DMA storage.
        // Called after FE reset as well as an ordinary close/open.
        if !hw.poll_idle() || (pending && hw.read(Control) & SERIAL_GO != 0) {
            dev.with(|l| l.state.phase = Phase::Stuck);
            return Err(ETIMEDOUT);
        }
        dev.forget_slots();
    }
    hw.zero_foe();
    if hw.soc().old_boundary != 0 {
        // MT7621: hardware cannot read entries that straddle a 1KiB line.
        for base in (0..ENTRIES as u16).step_by(128) {
            for i in [12, 25, 38, 51, 76, 89, 102] {
                hw.header(base + i, crate::wire::STATIC);
            }
        }
    }
    hw.fence();
    hw.write(Base, hw.foe_dma());
    // Forward/build on miss, mode 1 hashing and age scanning, 1024 << 4.
    let mut table = AGE | (3 << 4) | (1 << 14) | (1 << 16) | 4;
    if hw.soc().modern() {
        table |= 1 << 20;
    }
    if hw.soc().version < 3 {
        table |= 1 << 3;
    }
    hw.write(Table, table);
    hw.write(Protocol, u32::MAX);
    hw.cache(true);
    // IPv6 3T/5T/6RD; IPv4 NAT/NAPT/DS-Lite/fragment. The extra
    // MD-to-AP bypass and GRE-key flags apply only to NETSYS >= 2.
    let flow = (7 << 8) | (7 << 12) | (1 << 17);
    hw.write(
        Flow,
        flow | if hw.soc().modern() {
            (7 << 1) | (1 << 19)
        } else {
            3 << 6
        },
    );
    hw.write(UnboundAge, (1000 << 16) | 3);
    hw.write(Age0, (1 << 16) | 12);
    hw.write(Age1, (1 << 16) | 7);
    hw.write(Limit0, 0x3fff_3fff);
    hw.write(Limit1, (1 << 16) | 0x3fff);
    hw.write(Rate, (1 << 16) | 30);
    hw.write(Global, 1 | (3 << 2) | (1 << 9));
    hw.write(Cpu, 0);
    if hw.soc().modern() {
        hw.write(Cpu1, 0xcb777);
        hw.write(Sideband, 0x7f);
    }
    if hw.soc().accounting != 0 {
        hw.write(MibBase, hw.mib_dma());
        hw.modify(Mib, 1, 1);
        hw.modify(Mib, MIB_RD_CLEAR, MIB_RD_CLEAR);
        // Keep OpenWrt 6.12's distinct clear and set operands.
        hw.modify(MibCache, 1, MIB_RD_CLEAR);
    }
    dev.with(|l| {
        l.state.serial = Serial::default();
        l.state.phase = Phase::Running;
    });
    Ok(())
}

pub fn stop(dev: &mut Device<'_>) -> Result<()> {
    let hw = dev.hw();
    dev.with(|l| l.quiesce())?;
    for i in 0..ENTRIES as u16 {
        hw.header(i, 0);
    }
    hw.fence();
    hw.cache(false);
    hw.modify(Table, AGE | SCAN, 0);
    let ok = hw.poll_idle();
    if ok {
        hw.modify(Global, 1, 0);
        hw.write(Flow, 0);
    }
    dev.forget_slots();
    dev.with(|l| l.state.phase = if ok { Phase::Down } else { Phase::Stuck });
    if ok { Ok(()) } else { Err(ETIMEDOUT) }
}

pub fn reset(dev: &mut Device<'_>) -> Result<()> {
    dev.with(|l| l.quiesce())?;
    let hw = dev.hw();
    hw.modify(Table, KEEP, 0);
    hw.modify(Limit1, NON_TCP_KEEP, 0);
    hw.write(Keep, 0);
    hw.settle();
    hw.modify(Limit1, 0, NON_TCP_KEEP);
    hw.write(Keep, u32::MAX);
    hw.modify(Table, 0, 1 << 24);
    hw.modify(Table, 0, KEEP);
    hw.settle();
    hw.modify(Table, SCAN, 0);
    hw.settle();
    if !hw.poll_idle() {
        dev.with(|l| l.state.phase = Phase::Stuck);
        return Err(ETIMEDOUT);
    }
    Ok(())
}

pub fn storage(s: Soc) -> Result<(usize, usize)> {
    if !s.valid() {
        return Err(EINVAL);
    }
    Ok((
        ENTRIES * usize::from(s.stride),
        if s.accounting != 0 { ENTRIES * 16 } else { 0 },
    ))
}
