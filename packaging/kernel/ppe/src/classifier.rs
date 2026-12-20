// SPDX-License-Identifier: GPL-2.0-only
//! TC flower is a small instruction language. Decode once; no allocation
//! until match, rewrites, egress and engine have all been validated.
#![forbid(unsafe_code)]
use crate::platform::Request;
use crate::wire::{DOT1Q, Kind, Soc, Template};
use crate::{EINVAL, EOPNOTSUPP, Result};

/// Linux delivers host-order keys and untouched mangle bytes. Layout is
/// asserted against ppe_abi.h in both builds.
#[derive(Default)]
#[repr(C)]
pub struct Match {
    pub flags: u32,
    pub count: u32,
    pub src: [u32; 4],
    pub dst: [u32; 4],
    pub ports: u32,
    pub mac: [u8; 12],
    pub tpid: u16,
    pub vid: u16,
    pub family: u8,
    pub proto: u8,
    pub ingress: i8,
    pub reserved: u8,
}
const META: u32 = 1;
const CONTROL: u32 = 2;
const BASIC: u32 = 4;
const ADDRESS: u32 = 8;
const PORTS: u32 = 16;
const VLAN: u32 = 32;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Action {
    pub op: u32,
    pub offset: u32,
    pub mask: u32,
    pub value: u32,
}
const ETH: u32 = 1;
const IPV4: u32 = 2;
const TCP_UDP: u32 = 3;
const REDIRECT: u32 = 4;
const CSUM: u32 = 5;
const PUSH: u32 = 6;
const POP: u32 = 7;
const PPPOE: u32 = 8;

/// A resolved Linux path. Index is GMAC number or WDMA index, never
/// a fake net_device pointer or a WED reservation token.
#[repr(C)]
#[derive(Default)]
pub struct Output {
    pub wireless: u8,
    pub index: u8,
    pub dsa: i8,
    pub queue: u8,
    pub bss: u8,
    pub amsdu: u8,
    pub wcid: u16,
}

#[inline(always)]
fn valid(mac: [u8; 6]) -> bool {
    mac[0] & 1 == 0 && mac != [0; 6]
}

#[inline(always)]
fn ethernet_edit(mac: &mut [u8; 12], a: Action) -> Result<()> {
    if a.offset > 8 {
        return Err(EINVAL);
    }
    let offset = a.offset as usize;
    let bytes = a.value.to_ne_bytes();
    let (shift, n) = match a.mask {
        0 => (0, 4),
        65535 => (2, 2),
        0xffff_0000 => (0, 2),
        _ => return Err(EOPNOTSUPP),
    };
    let from = bytes.get(shift..shift + n).ok_or(EINVAL)?;
    mac.get_mut(offset + shift..offset + shift + n)
        .ok_or(EINVAL)?
        .copy_from_slice(from);
    Ok(())
}

#[inline(always)]
pub fn compile_into(
    req: &Request<'_>,
    s: Soc,
    fallback: i32,
    img: &mut Template,
) -> Result<(Kind, u8, Option<u8>)> {
    req.with_rule(|m, actions| {
        let mandatory = META | CONTROL | BASIC | ADDRESS;
        if m.flags & mandatory != mandatory {
            return Err(EOPNOTSUPP);
        }
        let chosen = if s.modern() && m.ingress >= 0 {
            i32::from(m.ingress)
        } else {
            fallback
        };
        if !(0..i32::from(s.engines)).contains(&chosen) {
            return Err(EINVAL);
        }
        let k = match m.family {
            0 => Kind::Bridge,
            4 => Kind::Napt,
            6 => Kind::Five6,
            _ => return Err(EOPNOTSUPP),
        };
        let bridge = k == Kind::Bridge;
        if bridge && m.flags & VLAN != 0 && m.tpid != DOT1Q {
            return Err(EOPNOTSUPP);
        }
        let mut mac = if bridge { m.mac } else { [0; 12] };
        let mut vlans = [0; 2];
        let mut n = 0usize;
        let mut pppoe = None;
        let mut redirect = None;
        let mut translated = [m.src[0], m.dst[0], m.ports];
        for i in 0..m.count {
            let a = if let Some(&cached) = actions.get(i as usize) {
                cached
            } else {
                req.action(i)?
            };
            match a.op {
                ETH | IPV4 | TCP_UDP if bridge => return Err(EOPNOTSUPP),
                ETH => ethernet_edit(&mut mac, a)?,
                IPV4 if k == Kind::Napt && a.mask == 0 => {
                    let value = u32::from_be(a.value);
                    match a.offset {
                        12 => translated[0] = value,
                        16 => translated[1] = value,
                        _ => return Err(EINVAL),
                    }
                }
                TCP_UDP if k == Kind::Napt => {
                    let value = u32::from_be(a.value);
                    match (a.offset, a.mask) {
                        (0, 0xffff) | (2, _) => {
                            translated[2] = (translated[2] & 0xffff_0000) | (value & 65535)
                        }
                        (0, 0xffff_0000 | 0) => {
                            translated[2] = (translated[2] & 65535) | (value & 0xffff_0000)
                        }
                        (0, _) => return Err(EOPNOTSUPP),
                        _ => return Err(EINVAL),
                    }
                }
                REDIRECT => redirect = Some(i),
                CSUM | POP => {}
                PUSH if n + usize::from(pppoe.is_some()) < 2 && a.offset == u32::from(DOT1Q) => {
                    *vlans.get_mut(n).ok_or(EINVAL)? = a.value as u16;
                    n += 1;
                }
                PPPOE if pppoe.is_none() && n < 2 => pppoe = Some(a.value as u16),
                _ => return Err(EOPNOTSUPP),
            }
        }
        let dst = [mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]];
        let src = [mac[6], mac[7], mac[8], mac[9], mac[10], mac[11]];
        if !valid(dst) || !valid(src) {
            return Err(EINVAL);
        }
        if (m.flags & PORTS != 0) == bridge {
            return Err(EOPNOTSUPP);
        }
        img.compile_into(s, k, m, dst, src, translated)?;
        for vid in vlans.into_iter().take(n) {
            img.vlan(s, vid)?;
        }
        if let Some(sid) = pppoe {
            img.pppoe(s, sid);
        }
        let out = req.output(redirect.ok_or(EOPNOTSUPP)?, &dst)?;
        let wed = if out.wireless != 0 {
            img.wireless(s, &out)?;
            Some(out.index)
        } else {
            let port = match out.index {
                0 => 1,
                1 => 2,
                2 if s.modern() => 15,
                _ => return Err(EOPNOTSUPP),
            };
            img.ethernet(s, port, u8::try_from(out.dsa).ok())?;
            None
        };
        Ok((k, chosen as u8, wed))
    })
}

const _: () = {
    assert!(size_of::<Match>() == 64);
    assert!(size_of::<Action>() == 16);
    assert!(size_of::<Output>() == 8);
};
