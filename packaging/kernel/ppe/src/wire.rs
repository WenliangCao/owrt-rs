// SPDX-License-Identifier: GPL-2.0-only
//! CPU-side FOE image. Fields are native little-endian words, not network
//! bytes. No Rust references to a DMA table or to a C tagged union.
#![forbid(unsafe_code)]

use crate::{EINVAL, ENOSPC, ENTRIES, Result};

pub const INVALID: u32 = 0;
pub const UNBOUND: u32 = 1;
pub const BOUND: u32 = 2;
pub const FIN: u32 = 3;
pub const STATE: u32 = 3 << 28;
pub const UDP: u32 = 1 << 30;
pub const STATIC: u32 = 1 << 31;
pub const ETH_IP: u16 = 0x0800;
pub const ETH_IPV6: u16 = 0x86dd;
pub const DOT1Q: u16 = 0x8100;
pub const PPP_SES: u16 = 0x8864;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Napt = 0,
    Route4 = 1,
    Bridge = 2,
    Dslite = 3,
    Route6 = 4,
    Five6 = 5,
    Sixrd = 7,
}
impl Kind {
    pub fn from_code(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::Napt,
            1 => Self::Route4,
            2 => Self::Bridge,
            3 => Self::Dslite,
            4 => Self::Route6,
            5 => Self::Five6,
            7 => Self::Sixrd,
            _ => return None,
        })
    }
    pub const fn ib2(self) -> usize {
        match self {
            Self::Napt | Self::Route4 => 4,
            Self::Bridge => 5,
            _ => 14,
        }
    }
    pub const fn mac(self) -> usize {
        match self {
            Self::Napt | Self::Route4 => 11,
            Self::Bridge => 6,
            _ => 15,
        }
    }
    pub const fn key_words(self) -> usize {
        match self {
            Self::Napt | Self::Route4 | Self::Dslite => 4,
            Self::Bridge => 5,
            _ => 10,
        }
    }
}

/// NETSYS revision and flow-offload revision are **not** the same on mt7622.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Soc {
    pub version: u8,
    pub offload: u8,
    pub stride: u8,
    pub ways: u8,
    pub accounting: u8,
    pub old_boundary: u8,
    pub engines: u8,
    pub reserved: u8,
}
impl Soc {
    pub fn valid(self) -> bool {
        matches!((self.version, self.stride), (1, 80) | (2, 96) | (3, 128))
            && matches!(self.ways, 2 | 4 | 8)
            && matches!(self.offload, 1 | 2)
            && (1..=3).contains(&self.engines)
            && self.accounting <= 1
    }
    pub const fn modern(self) -> bool {
        self.version >= 2
    }
    pub const fn ts(self) -> u32 {
        if self.modern() { 255 } else { 32767 }
    }
    pub const fn age(self, now: u32, ib1: u32) -> u32 {
        now.wrapping_sub(ib1) & self.ts()
    }
    pub const fn shift(self) -> u32 {
        if self.modern() { 23 } else { 25 }
    }
    const fn layer(self) -> u32 {
        if self.modern() { 14 } else { 16 }
    }
    const fn port(self) -> u32 {
        if self.modern() { 9 } else { 5 }
    }
    pub const fn identity(self) -> u32 {
        UDP | ((0x0fff_ffff >> self.shift()) << self.shift())
    }
    pub const fn code(self, ib1: u32) -> u8 {
        ((ib1 & 0x0fff_ffff) >> self.shift()) as u8
    }
    #[inline(always)]
    pub fn kind(self, ib1: u32) -> Option<Kind> {
        Kind::from_code(self.code(ib1))
    }
    #[inline(always)]
    pub fn bucket_kind(self, k: Kind, w: &[u32; 10]) -> Option<u16> {
        let (a, b, c) = match k {
            Kind::Napt | Kind::Route4 => (w[3], w[2], w[1]),
            Kind::Route6 | Kind::Five6 => {
                (w[4] ^ w[8] ^ w[9], w[3] ^ w[7] ^ w[5], w[2] ^ w[6] ^ w[1])
            }
            _ => return None,
        };
        let x = ((a & b) | (!a & c)).rotate_left(8) ^ a ^ b ^ c;
        Some((x ^ (x >> 16)).wrapping_mul(self.ways as u32) as u16 & (ENTRIES as u16 - 1))
    }
    #[inline(always)]
    pub fn bucket_words(self, w: &[u32; 10]) -> Option<u16> {
        self.bucket_kind(self.kind(w[0])?, w)
    }
}

/// Only the hardware comparison prefix plus kind and UDP, never stale MIB,
/// NAT output, timestamp, or tag flags. Bridge keys include ingress VID.
#[repr(transparent)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Key(pub [u32; 10]);

/// 128 B in staging, including reserved words preserved on a learnt child.
#[repr(transparent)]
#[derive(Clone, Copy, Default)]
pub struct Image(pub [u32; 32]);

/// TC rules do not need a full DMA image. Keep the 10-word comparison
/// prefix (including the translated tuple in unused IPv4 lanes), IB2
/// and 6 words of L2 actions. v2 winfo and v3 w3info are mutually
/// exclusive. A learnt bridge child keeps its own reserved hardware words.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Template {
    prefix: [u32; 10],
    ib2: u32,
    l2: [u32; 6],
}

fn be32(a: &[u8; 6]) -> u32 {
    u32::from_be_bytes([a[0], a[1], a[2], a[3]])
}
fn be16(a: &[u8; 6]) -> u32 {
    u16::from_be_bytes([a[4], a[5]]) as u32
}
impl Key {
    pub fn bridge(s: Soc, mac: &[u8; 12], vid: u16) -> Self {
        let mut k = Self::default();
        k.0[0] = (Kind::Bridge as u32) << s.shift();
        k.0[1] = u32::from_le_bytes([mac[0], mac[1], mac[2], mac[3]]);
        k.0[2] = u32::from_le_bytes([mac[4], mac[5], mac[6], mac[7]]);
        k.0[3] = u32::from_le_bytes([mac[8], mac[9], mac[10], mac[11]]);
        k.0[4] = u32::from(vid);
        k
    }
}

impl Image {
    pub fn state(&self) -> u32 {
        (self.0[0] & STATE) >> 28
    }
    pub fn key(&self, s: Soc) -> Option<Key> {
        Key::from_words(s, &self.0)
    }
    pub fn matches(&self, s: Soc, words: &[u32; 10]) -> bool {
        let Some(k) = s.kind(words[0]) else {
            return false;
        };
        let n = k.key_words();
        (self.0[0] ^ words[0]) & s.identity() == 0 && self.0.get(1..n) == words.get(1..n)
    }
    /// Inherit the bridge action only. Keep the learnt transport key.
    pub fn bridge_child(mut self, s: Soc, parent: &Template) -> Option<Self> {
        let k = s.kind(self.0[0])?;
        if k == Kind::Bridge {
            return None;
        }
        let l = k.mac();
        let mask = s.identity();
        self.0[0] = (self.0[0] & mask) | (parent.prefix[0] & !mask);
        parent.output(&mut self, s, k)?;
        if k == Kind::Napt {
            self.0.copy_within(1..4, 5);
        }
        if k as u8 >= 4 && self.0[l] >> 16 == u32::from(ETH_IP) {
            self.0[l] = (self.0[l] & 65535) | (u32::from(ETH_IPV6) << 16);
        }
        Some(self)
    }
    pub fn stamp(&mut self, s: Soc, now: u32) -> Option<()> {
        let k = s.kind(self.0[0])?;
        self.0[0] = (self.0[0] & !s.ts()) | (now & s.ts());
        if s.accounting != 0 {
            self.0[k.ib2()] |= if s.modern() { 1 << 15 } else { 1 << 10 };
        }
        Some(())
    }
}
impl Key {
    fn from_words(s: Soc, words: &[u32]) -> Option<Self> {
        let header = *words.first()?;
        let kind = s.kind(header)?;
        let mut key = Self::default();
        key.0[0] = header & s.identity();
        let n = kind.key_words();
        key.0.get_mut(1..n)?.copy_from_slice(words.get(1..n)?);
        if kind == Kind::Bridge {
            key.0[0] &= !UDP;
            key.0[4] &= 0xffff;
        }
        Some(key)
    }
}
impl Template {
    #[inline(always)]
    pub fn compile_into(
        &mut self,
        s: Soc,
        k: Kind,
        m: &crate::classifier::Match,
        dst: [u8; 6],
        src: [u8; 6],
        translated: [u32; 3],
    ) -> Result<()> {
        match k {
            Kind::Napt => {
                self.prefix[1] = m.src[0];
                self.prefix[2] = m.dst[0];
                self.prefix[3] = m.ports;
                self.prefix[4] = 0;
                self.prefix[5] = translated[0];
                self.prefix[6] = translated[1];
                self.prefix[7] = translated[2];
                self.prefix[8] = 0;
                self.prefix[9] = 0;
            }
            Kind::Five6 => {
                self.prefix[1..5].copy_from_slice(&m.src);
                self.prefix[5..9].copy_from_slice(&m.dst);
                self.prefix[9] = m.ports;
            }
            Kind::Bridge => self.prefix = Key::bridge(s, &m.mac, m.vid).0,
            _ => return Err(EINVAL),
        }
        self.prefix[0] =
            (BOUND << 28) | ((k as u32) << s.shift()) | if m.proto == 17 { UDP } else { 0 };
        self.prefix[0] |= if s.modern() {
            (1 << 20) | (1 << 22)
        } else {
            (1 << 22) | (1 << 24)
        };
        // The classifier has already rejected multicast/invalid MACs.
        self.ib2 = if s.modern() {
            (15 << 20) | if s.accounting != 0 { 1 << 15 } else { 0 }
        } else {
            (31 << 18)
                | if s.offload > 1 { 0 } else { 63 << 12 }
                | if s.accounting != 0 { 1 << 10 } else { 0 }
        };
        self.l2[0] = u32::from(if k == Kind::Five6 { ETH_IPV6 } else { ETH_IP }) << 16;
        self.l2[1] = be32(&dst);
        self.l2[2] = be16(&dst) << 16;
        self.l2[3] = be32(&src);
        self.l2[4] = be16(&src) << 16;
        self.l2[5] = 0;
        Ok(())
    }
    pub fn vlan(&mut self, s: Soc, vid: u16) -> Result<()> {
        let layer = 1 << s.layer();
        // DSA is resolved after pushes. No special DSA-before-VLAN path.
        match (self.prefix[0] >> s.layer()) & 7 {
            0 => {
                self.prefix[0] |= layer | (layer << 4);
                self.l2[0] |= u32::from(vid);
            }
            1 => {
                self.prefix[0] += layer;
                self.l2[2] |= u32::from(vid);
            }
            _ => return Err(ENOSPC),
        }
        Ok(())
    }
    pub fn pppoe(&mut self, s: Soc, sid: u16) {
        self.l2[0] = (self.l2[0] & 65535) | (u32::from(PPP_SES) << 16);
        self.prefix[0] |= 8 << s.layer();
        self.l2[4] |= u32::from(sid);
    }
    pub fn ethernet(&mut self, s: Soc, port: u8, dsa: Option<u8>) -> Result<()> {
        let queue = if let Some(dp) = dsa {
            if dp >= 8 {
                return Err(EINVAL);
            }
            let layer = 1 << s.layer();
            let tag = if self.prefix[0] & (7 * layer) == 0 {
                self.prefix[0] |= layer;
                0
            } else {
                256
            };
            self.prefix[0] &= !(layer << 4);
            self.l2[0] = (self.l2[0] & 65535) | ((tag | (1 << dp)) << 16);
            3 + dp
        } else {
            port.checked_sub(1).ok_or(EINVAL)?
        };
        self.ib2 |=
            (u32::from(port) << s.port()) | u32::from(queue) | if s.modern() { 256 } else { 16 };
        Ok(())
    }
    pub fn wireless(&mut self, s: Soc, wd: &crate::classifier::Output) -> Result<()> {
        let port = match wd.index {
            0 => 8,
            1 => 9,
            2 => 13,
            _ => return Err(EINVAL),
        };
        let ring = u32::from(wd.queue) & 3;
        let id = u32::from(wd.wcid);
        let bss = u32::from(wd.bss);
        if s.modern() {
            self.ib2 &= !(1 << 7);
            self.ib2 |= (ring << 17) | (1 << 19) | (port << 9);
            if s.version == 3 {
                // WCID and BSS are 16 and 8 bits. Pack the single AMSDU
                // flag here, not in an additional, otherwise empty word.
                self.l2[5] = id | (bss << 16) | (u32::from(wd.amsdu != 0) << 24);
            } else {
                self.l2[5] = (((id & 1023) << 6) | (bss & 63)) << 16;
            }
        } else {
            self.ib2 &= !(63 << 12);
            self.ib2 |= (1 << 17) | (u32::from(wd.index != 0) << 16) | (3 << 5);
            self.l2[2] = (self.l2[2] & 0xffff_0000) | (bss & 63) | ((id & 255) << 6) | (ring << 14);
        }
        Ok(())
    }
    fn output(&self, out: &mut Image, s: Soc, k: Kind) -> Option<()> {
        out.0[k.ib2()] = self.ib2;
        let pos = k.mac();
        let l2 = out.0.get_mut(pos..pos + 8)?;
        l2[..5].copy_from_slice(&self.l2[..5]);
        l2[5] = if s.version == 3 { 0 } else { self.l2[5] };
        l2[6] = if s.version == 3 {
            self.l2[5] & 0x00ff_ffff
        } else {
            0
        };
        l2[7] = if s.version == 3 {
            self.l2[5] & (1 << 24)
        } else {
            0
        };
        Some(())
    }
    #[inline(always)]
    pub fn build_v2_napt(&self, s: Soc, now: u32) -> [u32; 24] {
        let ib1 = (self.prefix[0] & !s.ts()) | (now & s.ts());
        let p = &self.prefix;
        let l = &self.l2;
        [
            ib1, p[1], p[2], p[3], self.ib2, p[5], p[6], p[7], p[8], p[9], 0, l[0], l[1], l[2],
            l[3], l[4], l[5], 0, 0, 0, 0, 0, 0, 0,
        ]
    }
    #[inline(never)]
    #[cold]
    pub fn build_image_kind(&self, s: Soc, k: Kind, now: u32) -> Option<Image> {
        let ib1 = (self.prefix[0] & !s.ts()) | (now & s.ts());
        let mut out = Image::default();
        out.0[..10].copy_from_slice(&self.prefix);
        self.output(&mut out, s, k)?;
        out.0[0] = ib1;
        Some(out)
    }
    #[inline(always)]
    pub fn words(&self) -> &[u32; 10] {
        &self.prefix
    }
    #[inline(always)]
    pub fn bridge(&self, s: Soc) -> bool {
        s.kind(self.prefix[0]) == Some(Kind::Bridge)
    }
    #[inline(always)]
    pub fn matches_kind(&self, s: Soc, k: Kind, w: &[u32; 10]) -> bool {
        let mask = if k == Kind::Bridge {
            s.identity() & !UDP
        } else {
            s.identity()
        };
        if (self.prefix[0] ^ w[0]) & mask != 0 {
            return false;
        }
        let p = &self.prefix;
        match k.key_words() {
            4 => p[1] == w[1] && p[2] == w[2] && p[3] == w[3],
            5 => p[1] == w[1] && p[2] == w[2] && p[3] == w[3] && p[4] == w[4],
            _ => p[1..10] == w[1..10],
        }
    }
    #[inline(always)]
    pub fn matches_words(&self, s: Soc, w: &[u32; 10]) -> bool {
        let Some(k) = s.kind(self.prefix[0]) else {
            return false;
        };
        self.matches_kind(s, k, w)
    }
}
