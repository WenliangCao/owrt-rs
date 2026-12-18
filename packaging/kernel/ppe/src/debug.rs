// SPDX-License-Identifier: GPL-2.0-only
//! Convert a stable CPU snapshot to the debugfs ABI without holding the
//! bottom-half lock over seq_file formatting or allocations.
#![forbid(unsafe_code)]
use crate::engine::Counters;
use crate::wire::{Image, Kind, Soc};

#[repr(C)]
#[derive(Default)]
pub struct Line {
    pub counts: Counters,
    pub src: [u32; 4],
    pub dst: [u32; 4],
    pub ports: u32,
    pub translated: [u32; 3],
    pub ib1: u32,
    pub ib2: u32,
    pub smac: [u8; 6],
    pub dmac: [u8; 6],
    pub etype: u16,
    pub vlan1: u16,
    pub vlan2: u16,
    pub state: u8,
    pub code: u8,
    pub v6: u8,
    pub have_ports: u8,
    pub nat: u8,
    pub known: u8,
}
fn mac(hi: u32, lo: u32) -> [u8; 6] {
    let [a, b, c, d] = hi.to_be_bytes();
    let [e, f] = ((lo >> 16) as u16).to_be_bytes();
    [a, b, c, d, e, f]
}
impl Line {
    pub fn from_snapshot(s: Soc, img: &Image, counts: Counters) -> Self {
        let w = &img.0;
        let code = s.code(w[0]);
        let kind = Kind::from_code(code);
        let mut line = Self {
            counts,
            ib1: w[0],
            code,
            state: img.state() as u8,
            ..Self::default()
        };
        match kind {
            Some(Kind::Napt | Kind::Route4 | Kind::Dslite) => {
                line.known = 1;
                line.src[0] = w[1];
                line.dst[0] = w[2];
                line.ports = w[3];
                line.have_ports = u8::from(kind != Some(Kind::Route4));
                // Matches the original's union view, including DS-Lite.
                line.translated.copy_from_slice(&w[5..8]);
                line.nat = 1;
            }
            Some(Kind::Route6 | Kind::Five6 | Kind::Sixrd) => {
                line.known = 1;
                line.src.copy_from_slice(&w[1..5]);
                line.dst.copy_from_slice(&w[5..9]);
                line.have_ports = u8::from(kind == Some(Kind::Five6));
                line.ports = w[9];
                line.v6 = 1;
            }
            _ => {}
        }
        let (ib, l) = if code >= 3 { (14, 15) } else { (4, 11) };
        line.ib2 = w[ib];
        line.smac = mac(w[l + 3], w[l + 4]);
        line.dmac = mac(w[l + 1], w[l + 2]);
        line.etype = ((w[l] >> 16) as u16).swap_bytes();
        line.vlan1 = w[l] as u16;
        line.vlan2 = w[l + 2] as u16;
        line
    }
}
const _: () = assert!(size_of::<Line>() == 96);
