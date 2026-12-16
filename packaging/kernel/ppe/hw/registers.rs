// SPDX-License-Identifier: GPL-2.0-only
//! NETSYS PPE programming, including the timed FE reset handshake.
#![forbid(unsafe_code)]

use super::Ppe;
use Reg::*;

/// Aligned offsets in the PPE window. See mtk_ppe_regs.h in the pinned kernel.
#[derive(Clone, Copy)]
#[repr(u32)]
pub(super) enum Reg {
    Global = 0x200,
    Flow = 0x204,
    Protocols = 0x208,
    Table = 0x21c,
    TableBase = 0x220,
    BindRate = 0x228,
    Limit0 = 0x22c,
    Limit1 = 0x230,
    KeepAlive = 0x234,
    UnboundAge = 0x238,
    BoundAge0 = 0x23c,
    BoundAge1 = 0x240,
    CpuPort = 0x248,
    CpuPort1 = 0x24c,
    Mtu0 = 0x30c,
    Mtu1 = 0x310,
    Cache = 0x320,
    Mib = 0x334,
    MibBase = 0x338,
    MibCommand = 0x33c,
    Mib0 = 0x340,
    Mib1 = 0x344,
    Mib2 = 0x348,
    Mib3 = 0x34c,
    MibCache = 0x350,
    Sbw = 0x374,
}

const ENABLE: u32 = 1;
const AGING: u32 = 0x1f << 7; // non-L4, unbound, TCP, UDP and FIN
const KEEP_ALIVE: u32 = 3 << 12;
const NTU_KEEP_ALIVE: u32 = 0xff << 16;
const SCAN: u32 = 3 << 16;
const CACHE_CLEAR: u32 = 1 << 9;
const MIB_START: u32 = 1 << 16;
const READ_CLEAR: u32 = 1 << 1;

impl Ppe {
    fn update(&self, reg: Reg, clear: u32, set: u32) {
        self.write(reg, (self.read(reg) & !clear) | set);
    }

    pub(super) fn clear_cache(&self) {
        self.update(Cache, 0, CACHE_CLEAR);
        self.update(Cache, CACHE_CLEAR, 0);
    }

    fn cache(&self, enable: bool) {
        self.clear_cache();
        self.update(Cache, ENABLE, u32::from(enable));
    }

    pub(super) fn mtu(&self, mtu: i32) {
        // Linux includes DSA and PPPoE overhead. Add the Ethernet header
        // and four bytes per transparent VLAN, with two 14-bit limits per word.
        let frame = |tags: u32| (mtu as u32).wrapping_add(14 + 4 * tags) & 0x3fff;
        self.write(Mtu0, frame(0) | (frame(1) << 16));
        self.write(Mtu1, frame(2) | (frame(3) << 16));
    }

    pub(super) fn configure(&self, version: u8, foe: u32, mib: Option<u32>) {
        // Log2(entries / 1024), forward-and-build on miss, hash mode 1,
        // age scan, no keepalive. The 80B selector also applies to v2 (96B).
        let mut table = 4 | (3 << 4) | AGING | (1 << 14) | (1 << 16);
        if version < 3 {
            table |= 1 << 3;
        }
        if version >= 2 {
            table |= 1 << 20;
        }
        self.write(TableBase, foe);
        self.write(Table, table);
        self.write(Protocols, u32::MAX);
        self.cache(true);

        // IPv6 route 3T/5T/6RD, IPv4 NAT/NAPT/DS-Lite and NAT fragments.
        // v2 adds MD bypass and GRE hash, v1 uses TCP/UDP fragmentation.
        let flow = (7 << 8) | (7 << 12) | (1 << 17);
        self.write(
            Flow,
            flow | if version >= 2 {
                (7 << 1) | (1 << 19)
            } else {
                3 << 6
            },
        );
        self.write(UnboundAge, (1000 << 16) | 3);
        self.write(BoundAge0, (1 << 16) | 12); // non-L4, UDP
        self.write(BoundAge1, (1 << 16) | 7); // FIN, TCP
        self.write(Limit0, (0x3fff << 16) | 0x3fff);
        self.write(Limit1, (1 << 16) | 0x3fff);
        self.write(BindRate, (1 << 16) | 30);
        // Drop bad L4/IP checksums and update dropped flows.
        self.write(Global, ENABLE | (3 << 2) | (1 << 9));
        self.write(CpuPort, 0);
        if version >= 2 {
            self.write(CpuPort1, 0xcb777);
            self.write(Sbw, 0x7f);
        }
        if let Some(base) = mib {
            self.write(MibBase, base);
            self.update(Mib, 0, ENABLE);
            self.update(Mib, 0, READ_CLEAR);
            // Preserve the image's asymmetric cache RMW (clear bit 0, set bit 1).
            self.update(MibCache, ENABLE, READ_CLEAR);
        }
    }

    pub(super) fn prepare_reset(&self) -> i32 {
        self.update(Table, KEEP_ALIVE, 0);
        self.update(Limit1, NTU_KEEP_ALIVE, 0);
        self.write(KeepAlive, 0);
        self.reset_delay();
        self.update(Limit1, 0, NTU_KEEP_ALIVE);
        self.write(KeepAlive, u32::MAX);
        self.update(Table, 0, 1 << 24); // select tick before re-enabling KA
        self.update(Table, 0, KEEP_ALIVE);
        self.reset_delay();
        self.update(Table, SCAN, 0);
        self.reset_delay();
        self.wait_idle()
    }

    pub(super) fn disable(&self) -> i32 {
        self.cache(false);
        self.update(Table, AGING | SCAN, 0);
        let err = self.wait_idle();
        if err != 0 {
            return err;
        }
        let err = self.drain_mib(MIB_START);
        if err == 0 {
            self.update(Global, ENABLE, 0);
            self.write(Flow, 0);
        }
        err
    }

    /// Serialize read-to-clear commands with both debugfs and flow accounting.
    /// After a timeout, don't overwrite an unfinished command or spend another
    /// second spinning for each of up to 16,384 entries in the same dump.
    pub(super) fn collect(
        &self,
        index: u16,
        version: u8,
        pending: bool,
        enabled: bool,
    ) -> Option<(u64, u64)> {
        if pending {
            if self.read(MibCommand) & MIB_START != 0 {
                return None;
            }
            self.pending(false);
        }
        self.write(MibCommand, MIB_START | u32::from(index));
        if !enabled {
            return None;
        }
        if !self.wait_mib(MIB_START) {
            self.pending(true);
            return None;
        }
        let a = u64::from(self.read(Mib0));
        let b = u64::from(self.read(Mib1));
        let c = u64::from(self.read(Mib2));
        Some(if version >= 3 {
            (a | (b << 32), c | (u64::from(self.read(Mib3)) << 32))
        } else {
            // Legacy parts share R1 between 48-bit bytes and 40-bit packets.
            (
                a | ((b & 0xffff) << 32),
                (b >> 16) | ((c & 0xff_ffff) << 16),
            )
        })
    }
}
