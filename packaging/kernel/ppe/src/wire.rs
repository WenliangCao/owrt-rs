// SPDX-License-Identifier: GPL-2.0-only
//! CPU-side FOE image. Fields are native little-endian words, not network
//! bytes. No Rust references to a DMA table or to a C tagged union.
#![forbid(unsafe_code)]

use crate::{EINVAL, ENOSPC, ENTRIES, Result};

pub const INVALID: u32 = 0;
pub const UNBOUND: u32 = 1;
pub const BOUND: u32 = 2;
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
    const fn shift(self) -> u32 {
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
    pub fn kind(self, ib1: u32) -> Option<Kind> {
        Kind::from_code(self.code(ib1))
    }
    pub fn bucket(self, key: &Key) -> Option<u16> {
        let w = &key.0;
        let (a, b, c) = match self.kind(w[0])? {
            Kind::Napt | Kind::Route4 => (w[3], w[2], w[1]),
            Kind::Route6 | Kind::Five6 => {
                (w[4] ^ w[8] ^ w[9], w[3] ^ w[7] ^ w[5], w[2] ^ w[6] ^ w[1])
            }
            _ => return None,
        };
        let x = ((a & b) | (!a & c)).rotate_left(8) ^ a ^ b ^ c;
        Some((x ^ (x >> 16)).wrapping_mul(self.ways as u32) as u16 & (ENTRIES as u16 - 1))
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

/// Last meaningful word of a software-generated v3 entry is AMSDU at 88.
/// Never truncate an entry copied from the device to this representation.
#[derive(Clone, Copy)]
pub struct Template(pub [u32; 23]);

#[derive(Clone, Copy, Default)]
pub struct Tuple {
    pub src: [u32; 4],
    pub dst: [u32; 4],
    pub ports: u32,
}

fn be32(a: &[u8; 6]) -> u32 {
    u32::from_be_bytes([a[0], a[1], a[2], a[3]])
}
fn be16(a: &[u8; 6]) -> u32 {
    u16::from_be_bytes([a[4], a[5]]) as u32
}
fn le32(a: &[u8; 6]) -> u32 {
    u32::from_le_bytes([a[0], a[1], a[2], a[3]])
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
    pub fn len(&self, s: Soc) -> usize {
        s.kind(self.0[0]).map_or(10, Kind::key_words)
    }
}

impl Image {
    pub fn state(&self) -> u32 {
        (self.0[0] & STATE) >> 28
    }
    pub fn key(&self, s: Soc) -> Option<Key> {
        let kind = s.kind(self.0[0])?;
        let mut key = Key::default();
        key.0[0] = self.0[0] & s.identity();
        let n = kind.key_words();
        key.0.get_mut(1..n)?.copy_from_slice(self.0.get(1..n)?);
        if kind == Kind::Bridge {
            key.0[0] &= !UDP;
            key.0[4] &= 0xffff;
        }
        Some(key)
    }
    pub fn template(&self) -> Template {
        let mut words = [0; 23];
        words.copy_from_slice(&self.0[..23]);
        Template(words)
    }
    pub fn prepare(s: Soc, kind: Kind, proto: u8, dst: [u8; 6], src: [u8; 6]) -> Self {
        let mut out = Self::default();
        let w = &mut out.0;
        let l = kind.mac();
        w[0] = (BOUND << 28) | ((kind as u32) << s.shift()) | if proto == 17 { UDP } else { 0 };
        w[0] |= if s.modern() {
            (1 << 20) | (1 << 22)
        } else {
            (1 << 22) | (1 << 24)
        };
        let mut ib2 = if s.modern() {
            15 << 20
        } else {
            (31 << 18) | if s.offload > 1 { 0 } else { 63 << 12 }
        };
        if dst[0] & 1 != 0 {
            ib2 |= if s.modern() { 1 << 13 } else { 1 << 8 };
        }
        let pad = 0xa5a5_a500 | u32::from(proto);
        match kind {
            Kind::Route4 => w[3] = pad,
            Kind::Route6 => w[9] = pad,
            Kind::Bridge => {
                w[1] = le32(&dst);
                w[2] = u32::from_le_bytes([dst[4], dst[5], src[0], src[1]]);
                w[3] = u32::from_le_bytes([src[2], src[3], src[4], src[5]]);
            }
            _ => {}
        }
        w[kind.ib2()] = ib2;
        w[l] = u32::from(if kind as u8 >= 4 { ETH_IPV6 } else { ETH_IP }) << 16;
        w[l + 1] = be32(&dst);
        w[l + 2] = be16(&dst) << 16;
        w[l + 3] = be32(&src);
        w[l + 4] = be16(&src) << 16;
        out
    }
    pub fn tuple4(&mut self, kind: Kind, t: &Tuple, egress: bool) -> Result<()> {
        let w = &mut self.0;
        let i = match kind {
            Kind::Napt if egress => 5,
            Kind::Napt | Kind::Route4 | Kind::Dslite => 1,
            Kind::Sixrd => 10,
            _ => return Err(EINVAL),
        };
        w[i] = t.src[0];
        w[i + 1] = t.dst[0];
        if matches!(kind, Kind::Napt | Kind::Dslite) {
            w[i + 2] = t.ports;
        }
        Ok(())
    }
    pub fn tuple6(&mut self, kind: Kind, t: &Tuple) -> Result<()> {
        let w = &mut self.0;
        match kind {
            Kind::Dslite => {
                w[4..8].copy_from_slice(&t.src);
                w[8..12].copy_from_slice(&t.dst);
            }
            Kind::Route6 | Kind::Five6 | Kind::Sixrd => {
                w[1..5].copy_from_slice(&t.src);
                w[5..9].copy_from_slice(&t.dst);
                if kind != Kind::Route6 {
                    w[9] = t.ports;
                }
            }
            _ => return Err(EINVAL),
        }
        Ok(())
    }
    pub fn vlan(&mut self, s: Soc, k: Kind, vid: u16) -> Result<()> {
        let l = k.mac();
        let layer = 1 << s.layer();
        let tag = layer << 4;
        let w = &mut self.0;
        match (w[0] >> s.layer()) & 7 {
            0 => {
                w[0] |= layer | tag;
                w[l] = (w[l] & 0xffff_0000) | u32::from(vid);
            }
            1 if w[0] & tag == 0 => {
                w[l] = (w[l] & 0xffff_0000) | (1 << 24) | u32::from(vid);
            }
            1 => {
                w[0] += layer;
                w[l + 2] = (w[l + 2] & 0xffff_0000) | u32::from(vid);
            }
            _ => return Err(ENOSPC),
        }
        Ok(())
    }
    pub fn pppoe(&mut self, s: Soc, k: Kind, sid: u16) {
        let l = k.mac();
        let w = &mut self.0;
        if w[0] & (7 << s.layer()) == 0 || w[0] & (16 << s.layer()) != 0 {
            w[l] = (w[l] & 65535) | (u32::from(PPP_SES) << 16);
        }
        w[0] |= 8 << s.layer();
        w[l + 4] = (w[l + 4] & 0xffff_0000) | u32::from(sid);
    }
    pub fn ethernet(&mut self, s: Soc, k: Kind, port: u8, dsa: Option<u8>) -> Result<()> {
        let l = k.mac();
        let w = &mut self.0;
        let queue = if let Some(dp) = dsa {
            if dp >= 8 {
                return Err(EINVAL);
            }
            let layer = 1 << s.layer();
            let tag = if w[0] & (7 * layer) == 0 {
                w[0] |= layer;
                0
            } else {
                256
            };
            w[0] &= !(layer << 4);
            w[l] = (w[l] & 65535) | ((tag | (1 << dp)) << 16);
            3 + dp
        } else {
            port.checked_sub(1).ok_or(EINVAL)?
        };
        w[k.ib2()] |=
            (u32::from(port) << s.port()) | u32::from(queue) | if s.modern() { 256 } else { 16 };
        Ok(())
    }
    pub fn wireless(&mut self, s: Soc, k: Kind, wd: &crate::classifier::Output) -> Result<()> {
        let l = k.mac();
        let ib = k.ib2();
        let w = &mut self.0;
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
            w[ib] &= !(1 << 7);
            w[ib] |= (ring << 17) | (1 << 19) | (port << 9);
            if s.version == 3 {
                w[l + 6] = id | (bss << 16);
                w[l + 7] = u32::from(wd.amsdu != 0) << 24;
            } else {
                w[l + 5] = (((id & 1023) << 6) | (bss & 63)) << 16;
            }
        } else {
            w[ib] &= !(63 << 12);
            w[ib] |= (1 << 17) | (u32::from(wd.index != 0) << 16) | (3 << 5);
            w[l + 2] = (w[l + 2] & 0xffff_0000) | (bss & 63) | ((id & 255) << 6) | (ring << 14);
        }
        Ok(())
    }
    /// Inherit the bridge action only. Keep the learnt transport key.
    pub fn bridge_child(mut self, s: Soc, parent: &Template) -> Option<Self> {
        let k = s.kind(self.0[0])?;
        if k == Kind::Bridge {
            return None;
        }
        let l = k.mac();
        let p = Kind::Bridge.mac();
        let mask = s.identity();
        self.0[0] = (self.0[0] & mask) | (parent.0[0] & !mask);
        self.0
            .get_mut(l..l + 8)?
            .copy_from_slice(parent.0.get(p..p + 8)?);
        self.0[k.ib2()] = parent.0[Kind::Bridge.ib2()];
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
impl Template {
    pub fn image(&self) -> Image {
        let mut out = Image::default();
        out.0[..23].copy_from_slice(&self.0);
        out
    }
    pub fn bridge(&self, s: Soc) -> bool {
        s.kind(self.0[0]) == Some(Kind::Bridge)
    }
    pub fn matches(&self, s: Soc, key: &Key) -> bool {
        let mask = if self.bridge(s) {
            s.identity() & !UDP
        } else {
            s.identity()
        };
        if (self.0[0] ^ key.0[0]) & mask != 0 {
            return false;
        }
        let n = key.len(s);
        self.0.get(1..n) == key.0.get(1..n)
    }
}
