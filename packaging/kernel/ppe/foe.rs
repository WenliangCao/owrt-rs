// SPDX-License-Identifier: GPL-2.0-only
//! Flow offload entry images for little-endian MediaTek NETSYS v1, v2 and v3.
//!
//! Operate on owned CPU snapshots, never live DMA memory. The device sees only
//! the first 80, 96 or 128 bytes. The software bridge key is a byte string, but
//! address and port arguments for IP tuples are host-order integers.

#![forbid(unsafe_code)]

// MTK_PPE_PKT_TYPE_* and the two metadata words in mtk_ppe.h.
const HNAPT: u8 = 0;
const IPV4_ROUTE: u8 = 1;
const BRIDGE: u8 = 2;
const DSLITE: u8 = 3;
const IPV6_3T: u8 = 4;
const IPV6_5T: u8 = 5;
const SIX_RD: u8 = 7;
const UDP: u32 = 1 << 30;
const BIND: u32 = 2 << 28;
const HASH_MASK: u16 = 0x3fff;
const ETH_IP: u32 = 0x0800;
const ETH_IPV6: u32 = 0x86dd;
const ETH_PPP_SES: u32 = 0x8864;
const EINVAL: i32 = -22;
const ENOSPC: i32 = -28;

// NETSYS v2 moves the VLAN layer, PPPoE, VLAN tag, cache, TTL and packet
// type fields down two bits. The type grows into the two bits freed above it.
fn layer(version: u8) -> u32 {
    if version >= 2 { 1 << 14 } else { 1 << 16 }
}

fn timestamp_mask(version: u8) -> u32 {
    if version >= 2 { 0xff } else { 0x7fff }
}

fn port_pair(src: u16, dst: u16) -> u32 {
    (u32::from(src) << 16) | u32::from(dst)
}

/// The largest FOE image. All bit patterns, including reserved types, are valid snapshots.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Foe(pub(crate) [u32; 32]);

impl Foe {
    pub(crate) fn packet_type(&self, version: u8) -> u8 {
        if version >= 2 {
            ((self.0[0] >> 23) & 31) as u8
        } else {
            ((self.0[0] >> 25) & 7) as u8
        }
    }

    pub(crate) fn state(&self) -> u8 {
        ((self.0[0] >> 28) & 3) as u8
    }

    pub(crate) fn is_bound(&self) -> bool {
        self.state() == 2
    }

    // Word offsets in the IPv4, software bridge and IPv6/tunnel layouts.
    pub(crate) fn ib2_index(&self, version: u8) -> usize {
        match self.packet_type(version) {
            HNAPT | IPV4_ROUTE => 4,
            BRIDGE => 5,
            _ => 14,
        }
    }

    pub(crate) fn l2_index(&self, version: u8) -> usize {
        match self.packet_type(version) {
            HNAPT | IPV4_ROUTE => 11,
            BRIDGE => 6,
            _ => 15,
        }
    }

    pub(crate) fn prepare(
        version: u8,
        offload_version: u8,
        kind: u8,
        protocol: u8,
        port: u8,
        src: [u8; 6],
        dst: [u8; 6],
    ) -> Self {
        let mut entry = Self::default();
        let multicast = u32::from(dst[0] & 1);
        let udp = if protocol == 17 { UDP } else { 0 };
        // IB1 requests binding, caching and TTL handling. IB2 selects the
        // accounting group and (only on first-generation offload) meter group.
        let (flags, groups) = if version >= 2 {
            (
                ((u32::from(kind) & 31) << 23) | (1 << 20) | (1 << 22),
                (0xf << 20) | (multicast << 13),
            )
        } else {
            let meter = if offload_version > 1 { 0 } else { 0x3f << 12 };
            (
                ((u32::from(kind) & 7) << 25) | (1 << 22) | (1 << 24),
                (0x1f << 18) | meter | (multicast << 8),
            )
        };
        entry.0[0] = BIND | udp | flags;
        entry.0[entry.ib2_index(version)] = groups;
        entry.set_pse_port(version, port);

        // Three-tuple flows replace the port pair by protocol and three
        // hardware-defined 0xa5 bytes. Bridge lookup hashes DA || SA || VID.
        let padded = 0xa5a5_a500 | u32::from(protocol);
        match kind {
            IPV4_ROUTE => entry.0[3] = padded,
            IPV6_3T => entry.0[9] = padded,
            BRIDGE => {
                entry.0[1] = u32::from_le_bytes([dst[0], dst[1], dst[2], dst[3]]);
                entry.0[2] = u32::from_le_bytes([dst[4], dst[5], src[0], src[1]]);
                entry.0[3] = u32::from_le_bytes([src[2], src[3], src[4], src[5]]);
            }
            _ => {}
        }
        // Rewrite fields split each MAC across one word and a high halfword.
        let l2 = entry.l2_index(version);
        entry.0[l2] = if kind >= IPV6_3T { ETH_IPV6 } else { ETH_IP } << 16;
        entry.0[l2 + 1] = u32::from_be_bytes([dst[0], dst[1], dst[2], dst[3]]);
        entry.0[l2 + 2] = u32::from_be_bytes([dst[4], dst[5], 0, 0]);
        entry.0[l2 + 3] = u32::from_be_bytes([src[0], src[1], src[2], src[3]]);
        entry.0[l2 + 4] = u32::from_be_bytes([src[4], src[5], 0, 0]);
        entry
    }

    pub(crate) fn set_ipv4_tuple(
        &mut self,
        version: u8,
        egress: bool,
        src: u32,
        sport: u16,
        dst: u32,
        dport: u16,
    ) -> Result<(), i32> {
        let kind = self.packet_type(version);
        let start = match kind {
            HNAPT if egress => 5,
            HNAPT | DSLITE | IPV4_ROUTE => 1,
            SIX_RD => 10, // IPv4 tunnel addresses follow the IPv6 ports.
            _ => return Err(EINVAL),
        };
        self.0[start] = src;
        self.0[start + 1] = dst;
        if matches!(kind, HNAPT | DSLITE) {
            self.0[start + 2] = port_pair(sport, dport);
        }
        Ok(())
    }

    pub(crate) fn set_ipv6_tuple(
        &mut self,
        version: u8,
        src: [u32; 4],
        sport: u16,
        dst: [u32; 4],
        dport: u16,
    ) -> Result<(), i32> {
        let start = match self.packet_type(version) {
            DSLITE => 4, // IPv6 tunnel addresses follow the IPv4 ports.
            IPV6_3T => 1,
            IPV6_5T | SIX_RD => {
                self.0[9] = port_pair(sport, dport);
                1
            }
            _ => return Err(EINVAL),
        };
        self.0[start..start + 4].copy_from_slice(&src);
        self.0[start + 4..start + 8].copy_from_slice(&dst);
        Ok(())
    }

    pub(crate) fn set_bridge_vlan(&mut self, vid: u16) {
        self.0[4] = u32::from(vid);
    }

    pub(crate) fn set_pse_port(&mut self, version: u8, port: u8) {
        let ib2 = &mut self.0[self.ib2_index(version)];
        let (mask, shift) = if version >= 2 { (15, 9) } else { (7, 5) };
        *ib2 = (*ib2 & !(mask << shift)) | ((u32::from(port) & mask) << shift);
    }

    pub(crate) fn set_queue(&mut self, version: u8, queue: u8) {
        let ib2 = &mut self.0[self.ib2_index(version)];
        let (mask, qos) = if version >= 2 {
            (127, 1 << 8)
        } else {
            (15, 1 << 4)
        };
        *ib2 = (*ib2 & !mask) | (u32::from(queue) & mask) | qos;
    }

    pub(crate) fn set_dsa(&mut self, version: u8, port: u8) {
        // The special tag takes the EtherType slot. Bit 8 signals a VLAN.
        let mut tag = 1u16.checked_shl(u32::from(port)).unwrap_or(0);
        let one = layer(version);
        if self.0[0] & (7 * one) == 0 {
            self.0[0] |= one;
        } else {
            tag |= 1 << 8;
        }
        self.0[0] &= !(one << 4);
        let l2 = self.l2_index(version);
        self.0[l2] = (self.0[l2] & 0xffff) | (u32::from(tag) << 16);
    }

    pub(crate) fn set_vlan(&mut self, version: u8, vid: u16) -> Result<(), i32> {
        let one = layer(version);
        let tag = one << 4;
        let l2 = self.l2_index(version);
        let slot = match self.0[0] & (7 * one) {
            0 => {
                self.0[0] |= tag | one;
                l2
            }
            n if n == one && self.0[0] & tag == 0 => {
                self.0[l2] |= 1 << 24; // VLAN bit inside the DSA special tag.
                l2
            }
            n if n == one => {
                self.0[0] += one;
                l2 + 2
            }
            _ => return Err(ENOSPC),
        };
        self.0[slot] = (self.0[slot] & 0xffff_0000) | u32::from(vid);
        Ok(())
    }

    pub(crate) fn set_pppoe(&mut self, version: u8, sid: u16) {
        let one = layer(version);
        let l2 = self.l2_index(version);
        if self.0[0] & (7 * one) == 0 || self.0[0] & (one << 4) != 0 {
            self.0[l2] = (self.0[l2] & 0xffff) | (ETH_PPP_SES << 16);
        }
        self.0[0] |= one << 3;
        self.0[l2 + 4] = (self.0[l2 + 4] & 0xffff_0000) | u32::from(sid);
    }

    pub(crate) fn set_wdma(
        &mut self,
        version: u8,
        index: u8,
        txq: u8,
        bss: u8,
        wcid: u16,
        amsdu: bool,
    ) {
        let l2 = self.l2_index(version);
        let ib2 = self.ib2_index(version);
        let ring = u32::from(txq) & 3;
        let bss = u32::from(bss);
        let wcid = u32::from(wcid);
        if matches!(version, 2 | 3) {
            // Meter group off, RX index and wireless metadata present.
            self.0[ib2] = (self.0[ib2] & !(1 << 7)) | (ring << 17) | (1 << 19);
            if version == 3 {
                self.0[l2 + 6] = wcid | (bss << 16);
                self.0[l2 + 7] = u32::from(amsdu) << 24;
            } else {
                let info = ((wcid & 0x3ff) << 6) | (bss & 63);
                self.0[l2 + 5] = (self.0[l2 + 5] & 0xffff) | (info << 16);
            }
        } else {
            // v1 reuses the second VLAN and meter group for WDMA metadata.
            self.0[ib2] = (self.0[ib2] & !(63 << 12)) | (1 << 17) | (u32::from(index != 0) << 16);
            let info = (ring << 14) | ((wcid & 255) << 6) | (bss & 63);
            self.0[l2 + 2] = (self.0[l2 + 2] & 0xffff_0000) | info;
        }
    }

    /// Base hardware slot of the two- or four-way bucket (PPE hash mode 1).
    pub(crate) fn hash(&self, version: u8, offset: u8) -> u16 {
        let w = &self.0;
        let (a, b, c) = match self.packet_type(version) {
            HNAPT | IPV4_ROUTE => (w[3], w[2], w[1]),
            IPV6_3T | IPV6_5T => (w[4] ^ w[8] ^ w[9], w[3] ^ w[7] ^ w[5], w[2] ^ w[6] ^ w[1]),
            _ => return HASH_MASK,
        };
        let mixed = ((a & b) | (!a & c)).rotate_left(8) ^ a ^ b ^ c;
        ((mixed ^ (mixed >> 16)) << offset.trailing_zeros()) as u16 & HASH_MASK
    }

    /// The receiver selects the key width. On RX this is the hardware entry,
    /// on stats refresh the software one. IB1 contributes only the UDP bit.
    pub(crate) fn matches(&self, version: u8, other: &Self) -> bool {
        if (self.0[0] ^ other.0[0]) & UDP != 0 {
            return false;
        }
        if self.packet_type(version) > DSLITE {
            self.0[1..10] == other.0[1..10]
        } else {
            self.0[1..4] == other.0[1..4]
        }
    }

    /// Overlay the bridge rewrite on an unbound hardware image in place.
    pub(crate) fn subflow(&mut self, version: u8, bridge: &Self) {
        let preserve = UDP | if version >= 2 { 31 << 23 } else { 7 << 25 };
        self.0[0] = (self.0[0] & preserve) | (bridge.0[0] & !preserve);
        let l2 = self.l2_index(version);
        self.0[l2..l2 + 8].copy_from_slice(&bridge.0[6..14]);
        let kind = self.packet_type(version);
        if kind == HNAPT {
            self.0.copy_within(1..4, 5);
        } else if kind >= IPV6_3T && self.0[l2] >> 16 == ETH_IP {
            self.0[l2] = (self.0[l2] & 0xffff) | (ETH_IPV6 << 16);
        }
        self.0[self.ib2_index(version)] = bridge.0[5];
    }

    pub(crate) fn idle(&self, version: u8, now: u32) -> u32 {
        now.wrapping_sub(self.0[0]) & timestamp_mask(version)
    }

    pub(crate) fn set_timestamp(&mut self, version: u8, now: u32) {
        let mask = timestamp_mask(version);
        self.0[0] = (self.0[0] & !mask) | (now & mask);
    }

    pub(crate) fn enable_mib(&mut self, version: u8) {
        self.0[self.ib2_index(version)] |= if version >= 2 { 1 << 15 } else { 1 << 10 };
    }
}
