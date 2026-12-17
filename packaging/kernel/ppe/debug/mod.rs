// SPDX-License-Identifier: GPL-2.0-only
//! Read-only PPE views. A row owns a single snapshot, never a DMA pointer.

mod platform;

use crate::foe::Foe;
use core::ffi::CStr;
use platform::Dump;

#[derive(Default)]
struct Row {
    foe: Foe,
    totals: Totals,
}

#[derive(Default)]
#[repr(C)]
struct Totals {
    bytes: u64,
    packets: u64,
}

struct Link {
    src: [u8; 6],
    dst: [u8; 6],
    etype: u16,
    vlan1: u16,
    vlan2: u16,
    ib2: u32,
}

fn mac(hi: u32, lo: u32) -> [u8; 6] {
    let [a, b, c, d] = hi.to_be_bytes();
    let [e, f, _, _] = lo.to_be_bytes();
    [a, b, c, d, e, f]
}

impl Row {
    fn visible(&self, bound_only: bool) -> bool {
        if bound_only {
            self.foe.is_bound()
        } else {
            self.foe.state() != 0
        }
    }

    fn show(&self, seq: &Dump, index: u16, version: u8) {
        let state = match self.foe.state() {
            1 => c"UNB",
            2 => c"BND",
            3 => c"FIN",
            _ => return,
        };
        let kind = self.foe.packet_type(version);
        let label: &CStr = match kind {
            0 => c"IPv4 5T",
            1 => c"IPv4 3T",
            3 => c"DS-LITE",
            4 => c"IPv6 3T",
            5 => c"IPv6 5T",
            7 => c"6RD",
            _ => c"UNKNOWN",
        };
        seq.header(index, state, label);
        let w = &self.foe.0;
        match kind {
            // The DS-Lite view also exposes words 5..=7 as the IPv4 new tuple.
            0 | 1 | 3 => {
                seq.ipv4(w[1], w[2], (kind != 1).then_some(w[3]));
                seq.new_tuple();
                seq.ipv4(w[5], w[6], (kind != 1).then_some(w[7]));
            }
            4 | 5 | 7 => seq.ipv6(
                [w[1], w[2], w[3], w[4]],
                [w[5], w[6], w[7], w[8]],
                (kind == 5).then_some(w[9]),
            ),
            _ => seq.unknown(),
        }

        // The diagnostic ABI uses the IPv4 layout for types 0..=2, even for
        // unrecognised hardware entries. The IPv6 tail ends at byte 80 on v1.
        let (ib2, l2) = if kind < 3 { (w[4], 11) } else { (w[14], 15) };
        let link = Link {
            src: mac(w[l2 + 3], w[l2 + 4]),
            dst: mac(w[l2 + 1], w[l2 + 2]),
            etype: u16::from_be((w[l2] >> 16) as u16),
            vlan1: w[l2] as u16,
            vlan2: w[l2 + 2] as u16,
            ib2,
        };
        seq.tail(w[0], &link, &self.totals);
    }
}
