//! FWx0 on disk. Lengths on the wire count the trailer, and for metadata
//! also its version and flags. No layout or alignment assumptions.

use crate::{Error, crc::Tables};

// Upstream keeps one complete block plus the final short block. This holds a
// full metadata/signature pair even when the last read ends on a boundary.
pub(crate) const BLOCK: usize = 32 * 1024;
const HEADER: usize = 8;
pub(crate) const TRAILER: usize = 16;
pub(crate) const MAGIC: &[u8; 4] = b"FWx0";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Signature,
    Metadata,
}

impl Kind {
    fn layout(self) -> (usize, usize) {
        match self {
            Self::Metadata => (HEADER, 30 * 1024),
            Self::Signature => (0, 1024),
        }
    }

    /// The lookahead byte distinguishes a full input from a truncated one
    /// before the first image write, including for non-seekable payloads.
    pub(crate) fn input(self, block: &mut [u8; BLOCK]) -> &mut [u8] {
        let (start, max) = self.layout();
        &mut block[start..=start + max]
    }

    pub(crate) fn stage(
        self,
        block: &mut [u8; BLOCK],
        length: usize,
    ) -> Result<Pending<'_>, Error> {
        let (start, max) = self.layout();
        if length > max {
            return Err(Error::Size);
        }
        block[..start].fill(0);
        Ok(Pending {
            kind: self,
            block,
            used: start + length,
        })
    }
}

/// Keep the header and payload at the front. Borrow the unused space for
/// scanning the old image, then overwrite the start of that scratch area
/// with the final trailer. Even maximum metadata leaves 2,040 bytes.
pub(crate) struct Pending<'a> {
    kind: Kind,
    block: &'a mut [u8; BLOCK],
    used: usize,
}

impl<'a> Pending<'a> {
    pub(crate) fn scratch(&mut self) -> &mut [u8] {
        &mut self.block[self.used..]
    }

    pub(crate) fn seal(self, tables: &Tables, prefix: u32) -> &'a [u8] {
        let size = self.used + TRAILER;
        let (body, trailer) = self.block[..size].split_at_mut(self.used);
        trailer[..4].copy_from_slice(MAGIC);
        trailer[4..8].copy_from_slice(&tables.update(prefix, body).to_be_bytes());
        trailer[8] = match self.kind {
            Kind::Signature => 0,
            Kind::Metadata => 1,
        };
        trailer[9..12].fill(0);
        trailer[12..].copy_from_slice(&(size as u32).to_be_bytes());
        &self.block[..size]
    }
}

pub(crate) struct Found<'a> {
    pub(crate) retained: &'a [u8],
    pub(crate) payload: &'a [u8],
}

/// A failed search can still have defined -T output. It can never authorize
/// an in-place truncate. Every slice borrows the bounded input window.
pub(crate) struct Miss<'a> {
    pub(crate) emit: [&'a [u8]; 3],
    pub(crate) reason: Error,
}

impl<'a> Miss<'a> {
    fn new(retained: &'a [u8], reason: Error) -> Self {
        Self {
            emit: [retained, &[], &[]],
            reason,
        }
    }
}

pub(crate) fn find<'a>(
    mut tail: &'a [u8],
    kind: Kind,
    tables: &Tables,
    prefix: u32,
) -> Result<Found<'a>, Miss<'a>> {
    let mut checksum = tables.update(prefix, tail);
    let mut skipped: &[u8] = &[];
    // The pinned reader requires bytes before the trailer. Also require
    // a nonempty prefix in the window before accepting a complete record.
    while tail.len() > TRAILER {
        let (before, trailer) = tail.split_at(tail.len() - TRAILER);
        if &trailer[..4] != MAGIC {
            // Compatibility on failure: after skipping a signature on a
            // metadata-less image, C emits its body BEFORE the last 16 bytes.
            return Err(Miss {
                emit: [before, skipped, trailer],
                reason: Error::Missing,
            });
        }
        checksum = tables.rewind(checksum, trailer);
        if checksum.to_be_bytes() != trailer[4..8] {
            return Err(Miss::new(before, Error::Crc));
        }
        let size =
            u32::from_be_bytes([trailer[12], trailer[13], trailer[14], trailer[15]]) as usize;
        // The reader accepts historical oversized records up to the C
        // read window. The writer has stricter, kind-specific limits.
        if !(TRAILER..=TRAILER + BLOCK).contains(&size) {
            return Err(Miss::new(before, Error::Size));
        }
        let Some(end) = tail.len().checked_sub(size) else {
            return Err(Miss::new(&[], Error::Data));
        };
        if end == 0 {
            return Err(Miss::new(&[], Error::Data));
        }
        let (retained, body) = before.split_at(end);
        skipped = match trailer[8] {
            0 if kind == Kind::Signature => {
                return Ok(Found {
                    retained,
                    payload: body,
                });
            }
            1 if kind == Kind::Signature => return Err(Miss::new(tail, Error::NoSignature)),
            1 => {
                let Some((header, payload)) = body.split_first_chunk::<HEADER>() else {
                    return Err(Miss::new(before, Error::Size));
                };
                if header[..4] == [0; 4] {
                    return Ok(Found { retained, payload });
                }
                &body[..payload.len()]
            }
            // An unrecognized type is not a signature. Like a newer metadata
            // version, skip it *only* after validating its CRC and bounds.
            _ => body,
        };
        checksum = tables.rewind(checksum, body);
        tail = retained;
    }
    Err(Miss::new(&[], Error::Header))
}
