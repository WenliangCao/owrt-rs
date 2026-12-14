//! Reflected IEEE CRC-32, all-ones seed, **no** final XOR. The checksum
//! covers the entire image before a trailer. It is not authentication.

/// Four 256-entry tables built once per command, not stored in the ELF.
/// The high byte of table 0 is a permutation; its inverse lets us peel
/// nested records in linear time without re-reading or re-hashing a prefix.
pub(crate) struct Tables {
    bytes: [[u32; 256]; 4],
    inverse: [u8; 256],
}

impl Tables {
    pub(crate) fn new() -> Self {
        let mut bytes = [[0; 256]; 4];
        let mut inverse = [0; 256];
        for byte in 0..=u8::MAX {
            let mut crc = u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
            bytes[0][usize::from(byte)] = crc;
            inverse[(crc >> 24) as usize] = byte;
        }
        for i in 0..256 {
            let mut crc = bytes[0][i];
            for j in 1..4 {
                crc = bytes[0][(crc & 255) as usize] ^ (crc >> 8);
                bytes[j][i] = crc;
            }
        }
        Self { bytes, inverse }
    }

    pub(crate) fn update(&self, mut crc: u32, data: &[u8]) -> u32 {
        let (words, tail) = data.as_chunks::<4>();
        for word in words {
            let [a, b, c, d] = (crc ^ u32::from_le_bytes(*word)).to_le_bytes();
            crc = self.bytes[3][usize::from(a)]
                ^ self.bytes[2][usize::from(b)]
                ^ self.bytes[1][usize::from(c)]
                ^ self.bytes[0][usize::from(d)];
        }
        for &b in tail {
            crc = self.bytes[0][usize::from(crc as u8 ^ b)] ^ (crc >> 8);
        }
        crc
    }

    pub(crate) fn rewind(&self, mut crc: u32, suffix: &[u8]) -> u32 {
        for &b in suffix.iter().rev() {
            let index = self.inverse[(crc >> 24) as usize];
            crc = ((crc ^ self.bytes[0][usize::from(index)]) << 8) | u32::from(index ^ b);
        }
        crc
    }
}
