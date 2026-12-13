//! RFC 1321 compatibility digest for change detection and rpcd file.md5.
//! Never authenticate with a bare digest. The opt-in DHCPv6 client also
//! uses this primitive *inside* the legacy RFC 2104 HMAC construction.
use std::io::{self, Read};

/// RFC 1321 MD5 over an in-memory slice.
pub fn md5(input: &[u8]) -> [u8; 16] {
    let mut digest = Md5::new();
    digest.update(input);
    digest.finish()
}

/// Hash a reader with fixed memory; interrupted reads are retried.
pub fn md5_reader(reader: &mut impl Read) -> io::Result<[u8; 16]> {
    let mut digest = Md5::new();
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return Ok(digest.finish()),
            Ok(n) => digest.update(&buffer[..n]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

/// Incremental RFC 1321 compatibility checksum. Never use as authentication.
pub struct Md5 {
    state: [u32; 4],
    block: [u8; 64],
    used: usize,
    bit_len: u64,
}

impl Default for Md5 {
    fn default() -> Self {
        Self::new()
    }
}

impl Md5 {
    /// Start an empty checksum.
    pub fn new() -> Self {
        Self {
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476],
            block: [0; 64],
            used: 0,
            bit_len: 0,
        }
    }

    /// Append the next ordered chunk without allocating.
    pub fn update(&mut self, mut input: &[u8]) {
        self.bit_len = self
            .bit_len
            .wrapping_add((input.len() as u64).wrapping_mul(8));
        if self.used != 0 {
            let n = (64 - self.used).min(input.len());
            self.block[self.used..self.used + n].copy_from_slice(&input[..n]);
            self.used += n;
            input = &input[n..];
            if self.used < 64 {
                return;
            }
            Self::compress(&mut self.state, &self.block);
            self.used = 0;
        }
        let (blocks, tail) = input.as_chunks::<64>();
        for block in blocks {
            Self::compress(&mut self.state, block);
        }
        self.block[..tail.len()].copy_from_slice(tail);
        self.used = tail.len();
    }

    /// Consume the state and return the 16 raw bytes.
    pub fn finish(mut self) -> [u8; 16] {
        self.block[self.used] = 0x80;
        self.block[self.used + 1..].fill(0);
        if self.used >= 56 {
            Self::compress(&mut self.state, &self.block);
            self.block = [0; 64];
        }
        self.block[56..].copy_from_slice(&self.bit_len.to_le_bytes());
        Self::compress(&mut self.state, &self.block);
        let mut out = [0; 16];
        for (slot, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            slot.copy_from_slice(&word.to_le_bytes());
        }
        out
    }

    fn compress(state: &mut [u32; 4], chunk: &[u8; 64]) {
        // RFC 1321 §3.4, table T[1..64]. These words are part of the algorithm,
        // not per-message state or subject to platform libm rounding.
        const K: [u32; 64] = [
            0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
            0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
            0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
            0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
            0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
            0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
            0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
            0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
            0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
            0xeb86d391,
        ];
        const ROTATE: [[u32; 4]; 4] = [
            [7, 12, 17, 22],
            [5, 9, 14, 20],
            [4, 11, 16, 23],
            [6, 10, 15, 21],
        ];
        let [mut a, mut b, mut c, mut d] = *state;
        let mut m = [0; 16];
        for (word, bytes) in m.iter_mut().zip(chunk.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*bytes);
        }
        let mut step = |i: usize, g: usize, f: fn(u32, u32, u32) -> u32| {
            let sum = a
                .wrapping_add(f(b, c, d))
                .wrapping_add(K[i])
                .wrapping_add(m[g]);
            [a, b, c, d] = [
                d,
                b.wrapping_add(sum.rotate_left(ROTATE[i / 16][i % 4])),
                b,
                c,
            ];
        };
        // Keep each round's Boolean function and index progression constant.
        for i in 0..16 {
            step(i, i, |b, c, d| (b & c) | (!b & d));
        }
        for i in 16..32 {
            step(i, (5 * i + 1) % 16, |b, c, d| (d & b) | (!d & c));
        }
        for i in 32..48 {
            step(i, (3 * i + 5) % 16, |b, c, d| b ^ c ^ d);
        }
        for i in 48..64 {
            step(i, 7 * i % 16, |b, c, d| c ^ (b | !d));
        }
        for (state, word) in state.iter_mut().zip([a, b, c, d]) {
            *state = state.wrapping_add(word);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::md5;

    fn hex(digest: [u8; 16]) -> String {
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn md5_matches_the_rfc_vectors() {
        assert_eq!(hex(md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(md5(b"a")), "0cc175b9c0f1b6a831c399e269772661");
        assert_eq!(hex(md5(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(md5(b"message digest")),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
        assert_eq!(
            hex(md5(b"abcdefghijklmnopqrstuvwxyz")),
            "c3fcd3d76192e4007dfb496cca67e13b"
        );
        assert_eq!(
            hex(md5(
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
            )),
            "d174ab98d277d9f5a5611c2c9f419d9f"
        );
        assert_eq!(
            hex(md5(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            )),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn streaming_padding_boundaries_and_short_reads() {
        use std::io::{self, Read};
        struct ShortReads<'a>(&'a [u8], usize);
        impl Read for ShortReads<'_> {
            fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
                let n = output.len().min(self.0.len()).min(self.1);
                output[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        // Independent Python hashlib reference values, data[i] = i % 251.
        for (len, expected) in [
            (0, "d41d8cd98f00b204e9800998ecf8427e"),
            (1, "93b885adfe0da089cdf634904fd59f71"),
            (55, "6912ee65fff2d9f9ce2508cddf8bcda0"),
            (56, "51fdd1acda72405dfdfa03fcb85896d7"),
            (63, "48a6295221902e8e0938f773a7185e72"),
            (64, "b2d3f56bc197fd985d5965079b5e7148"),
            (65, "8bd7053801c768420faf816fadba971c"),
            (127, "8402b21e7bc7906493bae0dac017f1f9"),
            (128, "37eff01866ba3f538421b30b7cbefcac"),
            (129, "46f986692847558fc38b0cece591c20f"),
            (8191, "7f2ec389f48edf255a5841b7aa2506c4"),
            (8192, "5756928d3feb9c830c61f92b56416d95"),
            (8193, "d70940b0f2d0a8ac92655d222ce0ecd5"),
            (65537, "4c2641c7fe5c93d3aed7c406629ff0ab"),
        ] {
            let input: Vec<_> = (0..len).map(|i| (i % 251) as u8).collect();
            assert_eq!(hex(md5(&input)), expected);
            for chunk in [1, 7, 63, 64, 65, 8192] {
                assert_eq!(
                    hex(super::md5_reader(&mut ShortReads(&input, chunk)).unwrap()),
                    expected,
                    "len={len}, chunk={chunk}"
                );
            }
        }
    }

    #[test]
    fn reader_retries_interruption_and_propagates_failure() {
        use std::io::{self, Read};
        struct Reader(usize, bool);
        impl Read for Reader {
            fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
                self.0 += 1;
                match self.0 {
                    1 => Err(io::ErrorKind::Interrupted.into()),
                    2 => {
                        output[..3].copy_from_slice(b"abc");
                        Ok(3)
                    }
                    _ if self.1 => Err(io::ErrorKind::PermissionDenied.into()),
                    _ => Ok(0),
                }
            }
        }
        assert_eq!(
            super::md5_reader(&mut Reader(0, false)).unwrap(),
            super::md5(b"abc")
        );
        assert_eq!(
            super::md5_reader(&mut Reader(0, true)).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
