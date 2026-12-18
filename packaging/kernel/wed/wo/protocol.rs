// SPDX-License-Identifier: GPL-2.0-only
//! WO image and CCIF formats from mtk_wed_wo.h. All offsets are byte offsets.
//! Firmware and messages can be misaligned, truncated, or contain bad lengths.
#![forbid(unsafe_code)]

pub(super) const FRAME: usize = 1504;
pub(super) const HEADER: usize = 32;
pub(super) const RXCNT_INFO: u8 = 22;
pub(super) const MODULE_WO: i32 = 1;
const RSP: u16 = 1;
const NEED_RSP: u16 = 2;
const FROM_TO_WO: u16 = 4;
const TRAILER: usize = 36;
const REGION: usize = 40;

#[derive(Default)]
pub(super) struct Sequence(u16);

impl Sequence {
    /// Sequence zero belongs to messages that do not expect a response.
    pub fn issue(&mut self, wait: bool) -> u16 {
        if !wait {
            return 0;
        }
        self.0 = self.0.wrapping_add(1).max(1);
        self.0
    }
}

pub(super) fn header(id: i32, cmd: u8, seq: u16, size: u16) -> [u8; HEADER] {
    let flags = if id == MODULE_WO { FROM_TO_WO } else { 0 } | if seq != 0 { NEED_RSP } else { 0 };
    let mut out = [0; HEADER];
    out[1] = cmd;
    out[2..4].copy_from_slice(&size.to_le_bytes());
    out[4..6].copy_from_slice(&seq.to_le_bytes());
    out[6..8].copy_from_slice(&flags.to_le_bytes());
    out
}

pub(super) enum Event<'a> {
    Response(u16, &'a [u8]),
    Log(&'a [u8]),
    Profile(&'a [u8]),
    RxStats(&'a [u8]),
}

pub(super) fn parse(frame: &[u8]) -> Option<Event<'_>> {
    let (hdr, payload) = frame.split_first_chunk::<HEADER>()?;
    let len = u16::from_le_bytes([hdr[2], hdr[3]]) as usize;
    if hdr[0] != 0 || len != frame.len() || len > FRAME {
        return None;
    }
    if u16::from_le_bytes([hdr[6], hdr[7]]) & RSP != 0 {
        let seq = u16::from_le_bytes([hdr[4], hdr[5]]);
        return Some(Event::Response(seq, payload));
    }
    match hdr[1] {
        1 => Some(Event::Log(payload)),
        2 => Some(Event::Profile(payload)),
        3 => Some(Event::RxStats(payload)),
        _ => None,
    }
}

pub(super) fn profiles(bytes: &[u8]) -> impl Iterator<Item = [u32; 4]> {
    bytes.as_chunks::<16>().0.iter().map(|r| {
        let (words, _) = r.as_chunks::<4>();
        [words[0], words[1], words[2], words[3]].map(u32::from_le_bytes)
    })
}

/// The first word counts complete 20-byte mtk_wed_wo_rx_stats records.
/// An invalid count invalidates the whole event, including any complete prefix.
pub(super) fn stats(bytes: &[u8]) -> &[[u8; 20]] {
    let Some((count, payload)) = bytes.split_first_chunk::<4>() else {
        return &[];
    };
    payload
        .as_chunks::<20>()
        .0
        .get(..u32::from_le_bytes(*count) as usize)
        .unwrap_or_default()
}

/// Only the first matching response is retained. Linux serializes callers, so
/// the maximum number of pending requests is one. Most acknowledgments need
/// no body. RXCNT_INFO must invoke its callbacks in the waiting thread.
pub(super) struct Reply {
    expected: u16,
    stats: bool,
    len: u16,
    bytes: [u8; FRAME - HEADER],
}

impl Reply {
    pub fn arm(&mut self, seq: u16, cmd: u8) {
        self.expected = seq;
        self.stats = cmd == RXCNT_INFO;
        self.len = 0;
    }

    pub fn accept(&mut self, seq: u16, payload: &[u8]) -> bool {
        if seq == 0 || seq != self.expected {
            return false;
        }
        if self.stats {
            let Some(dest) = self.bytes.get_mut(..payload.len()) else {
                return false;
            };
            dest.copy_from_slice(payload);
            self.len = payload.len() as u16;
        }
        self.expected = 0;
        true
    }

    pub fn finish(&mut self) -> &[u8] {
        self.expected = 0;
        self.bytes.get(..usize::from(self.len)).unwrap_or_default()
    }
}

// Each region has an absolute destination. Only the three windows advertised
// by this device are valid targets. Loader registers never receive image bytes.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Window {
    pub start: u32,
    pub size: u32,
}

pub(super) struct Image<'a> {
    pub trailer: &'a [u8; TRAILER],
    pub ilm: &'a [u8],
    pub emi: &'a [u8],
    pub data: Option<&'a [u8]>,
}

impl<'a> Image<'a> {
    /// Validate every source and destination before the first memcpy_toio.
    /// The stock MT7981 image includes 36 padding bytes before the table.
    pub fn decode(bytes: &'a [u8], ilm: Window, emi: Window, data: Window) -> Option<Self> {
        let (sections, trailer) = bytes.split_last_chunk::<TRAILER>()?;
        let table = usize::from(trailer[2]) * REGION;
        let (mut body, entries) = sections.split_at_checked(sections.len().checked_sub(table)?)?;
        let (mut i, mut e, mut d) = (None, None, None);
        for entry in entries.as_chunks::<REGION>().0 {
            let start = u32::from_le_bytes([entry[16], entry[17], entry[18], entry[19]]);
            let size = u32::from_le_bytes([entry[20], entry[21], entry[22], entry[23]]);
            let (dest, window) = if start == ilm.start {
                (&mut i, ilm)
            } else if start == emi.start {
                (&mut e, emi)
            } else if start == data.start {
                (&mut d, data)
            } else {
                return None;
            };
            if size == 0 || size > window.size || dest.is_some() {
                return None;
            }
            let (section, next) = body.split_at_checked(size as usize)?;
            *dest = Some(section);
            body = next;
        }
        Some(Self {
            trailer,
            ilm: i?,
            emi: e?,
            data: d,
        })
    }
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
