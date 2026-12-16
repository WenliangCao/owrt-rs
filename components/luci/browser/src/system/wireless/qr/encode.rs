//! QR Model 2, byte mode. A Wi-Fi record always contains semicolons,
//! so neither numeric nor alphanumeric segmentation can encode it alone.
//! Keep this in the browser: there is no QR generation HTTP endpoint.
//!
//! Versions 1..40, L/M/Q/H. Standard block subdivision and parity sizes;
//! the selected correction level is never silently increased.
use std::fmt::Write as _;

const PARITY: [[u8; 40]; 4] = [
    [
        7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28, 28, 28, 30,
        30, 26, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
    ],
    [
        10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28,
        28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28,
    ],
    [
        13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30, 28, 30, 30,
        30, 30, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
    ],
    [
        17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28, 30, 24, 30,
        30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30,
    ],
];
const BLOCKS: [[u8; 40]; 4] = [
    [
        1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8, 8, 9, 9, 10, 12, 12, 12, 13,
        14, 15, 16, 17, 18, 19, 19, 20, 21, 22, 24, 25,
    ],
    [
        1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23,
        25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49,
    ],
    [
        1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20, 23, 23, 25, 27, 29,
        34, 34, 35, 38, 40, 43, 45, 48, 51, 53, 56, 59, 62, 65, 68,
    ],
    [
        1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25, 25, 34, 30, 32, 35,
        37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 70, 74, 77, 81,
    ],
];

#[derive(Clone, Copy)]
pub(super) enum Level {
    Low,
    Medium,
    Quartile,
    High,
}

impl Level {
    pub fn parse(code: &str) -> Option<Self> {
        match code {
            "L" => Some(Self::Low),
            "M" => Some(Self::Medium),
            "Q" => Some(Self::Quartile),
            "H" => Some(Self::High),
            _ => None,
        }
    }
    fn format_bits(self) -> usize {
        [1, 0, 3, 2][self as usize]
    }
}

struct Plan {
    version: usize,
    parity: usize,
    blocks: usize,
    capacity: usize,
}

impl Plan {
    fn select(bytes: usize, level: Level) -> Option<Self> {
        let index = level as usize;
        for version in 1..=40 {
            let align = version / 7 + 2;
            let mut available = (16 * version + 128) * version + 64;
            if version > 1 {
                available -= (25 * align - 10) * align - 55
            }
            if version >= 7 {
                available -= 36
            }
            let blocks = usize::from(BLOCKS[index][version - 1]);
            let parity = usize::from(PARITY[index][version - 1]);
            let capacity = available / 8 - blocks * parity;
            if bytes <= capacity - 2 - usize::from(version >= 10) {
                return Some(Self {
                    version,
                    parity,
                    blocks,
                    capacity,
                });
            }
        }
        None
    }

    fn payload(&self, data: &[u8]) -> Vec<u8> {
        // 4 mode bits, 8 or 16 length bits, bytes, 4 zero terminator
        // bits. Exactly byte-aligned; do not allocate a bit per byte.
        let size = data.len();
        let mut stream = Vec::with_capacity(self.capacity);
        if self.version < 10 {
            stream.push(0x40 | (size >> 4) as u8);
        } else {
            stream.push(0x40);
            stream.push((size >> 4) as u8);
        }
        let mut hi = (size as u8) << 4;
        for &byte in data {
            stream.push(hi | (byte >> 4));
            hi = byte << 4;
        }
        stream.push(hi);
        for i in 0..self.capacity - stream.len() {
            stream.push([0xec, 0x11][i & 1])
        }
        stream
    }

    fn interleave(&self, data: &[u8]) -> Vec<u8> {
        let stream = self.payload(data);
        let short = self.capacity / self.blocks;
        let first_long = self.blocks - self.capacity % self.blocks;
        let generator = generator(self.parity);
        let mut words = vec![0; self.capacity + self.parity * self.blocks];
        let mut offset = 0;
        let mut ecc = vec![0; self.parity];
        for block in 0..self.blocks {
            let len = short + usize::from(block >= first_long);
            let data = &stream[offset..offset + len];
            for (i, &n) in data.iter().enumerate() {
                let place = if i == short {
                    self.blocks * short + block - first_long
                } else {
                    i * self.blocks + block
                };
                words[place] = n;
            }
            ecc.fill(0);
            for &n in data {
                let coefficient = ecc[0] ^ n;
                ecc.copy_within(1.., 0);
                ecc[self.parity - 1] = 0;
                for (target, &base) in ecc.iter_mut().zip(&generator) {
                    *target ^= product(base, coefficient);
                }
            }
            for (i, &n) in ecc.iter().enumerate() {
                words[self.capacity + i * self.blocks + block] = n;
            }
            offset += len;
        }
        words
    }
}

// GF(256) modulo x^8 + x^4 + x^3 + x^2 + 1.
fn product(mut x: u8, mut y: u8) -> u8 {
    let mut out = 0;
    while y != 0 {
        if y & 1 != 0 {
            out ^= x
        }
        x = if x & 0x80 == 0 {
            x << 1
        } else {
            (x << 1) ^ 0x1d
        };
        y >>= 1;
    }
    out
}

fn generator(degree: usize) -> Vec<u8> {
    // Monic polynomial; omit its leading coefficient.
    let mut coefficients = vec![0; degree];
    let mut root = 1;
    for k in 0..degree {
        for j in (1..=k).rev() {
            coefficients[j] ^= product(coefficients[j - 1], root);
        }
        coefficients[0] ^= root;
        root = product(root, 2);
    }
    coefficients
}

#[derive(Clone, Copy)]
enum Module {
    Symbol(bool),
    Data(bool),
}

impl Module {
    fn dark(self) -> bool {
        match self {
            Self::Symbol(b) | Self::Data(b) => b,
        }
    }
}

struct Grid {
    width: usize,
    grid: Vec<Module>,
}

fn bch(value: usize, degree: usize, polynomial: usize) -> usize {
    let mut rest = value << degree;
    while rest >= (1 << degree) {
        rest ^= polynomial << (rest.ilog2() as usize - degree);
    }
    (value << degree) | rest
}

impl Grid {
    fn new(version: usize) -> Self {
        let n = 17 + 4 * version;
        let mut g = Self {
            width: n,
            grid: vec![Module::Data(false); n * n],
        };
        for i in 0..n {
            g.set(i, 6, i % 2 == 0);
            g.set(6, i, i % 2 == 0);
        }
        for (x, y) in [(3, 3), (n - 4, 3), (3, n - 4)] {
            g.target(x, y, 4);
        }
        if version >= 2 {
            let count = version / 7 + 2;
            let spacing = if version == 32 {
                26
            } else {
                2 * ((2 * version + 2).div_ceil(count - 1))
            };
            let position = |i: usize| {
                if i == 0 {
                    6
                } else {
                    n - 7 - spacing * (count - 1 - i)
                }
            };
            for i in 0..count {
                for j in 0..count {
                    if i == 0 && (j == 0 || j == count - 1) || j == 0 && i == count - 1 {
                        continue;
                    }
                    g.target(position(i), position(j), 2);
                }
            }
        }
        if version >= 7 {
            let value = bch(version, 12, 0x1f25);
            for bit in 0..18 {
                let (x, y) = (n - 11 + bit % 3, bit / 3);
                let dark = value & (1 << bit) != 0;
                g.set(x, y, dark);
                g.set(y, x, dark);
            }
        }
        // Reserve both format bands before walking the data cells.
        g.format(Level::Low, 0);
        g
    }
    fn set(&mut self, x: usize, y: usize, dark: bool) {
        self.grid[y * self.width + x] = Module::Symbol(dark);
    }
    fn target(&mut self, x: usize, y: usize, radius: usize) {
        let span = |c: usize| c.saturating_sub(radius)..=c + radius;
        for v in span(y) {
            for u in span(x) {
                if u < self.width && v < self.width {
                    let distance = v.abs_diff(y).max(u.abs_diff(x));
                    self.set(
                        u,
                        v,
                        if radius == 4 {
                            distance != 4 && distance != 2
                        } else {
                            distance != 1
                        },
                    );
                }
            }
        }
    }
    fn format(&mut self, level: Level, mask: usize) {
        let n = self.width;
        let value = bch(level.format_bits() * 8 + mask, 10, 0x537) ^ 0x5412;
        let bit = |i: usize| value & (1 << i) != 0;
        for i in 0..=5 {
            self.set(8, i, bit(i));
            self.set(i, 8, bit(14 - i));
        }
        self.set(8, 7, bit(6));
        self.set(8, 8, bit(7));
        self.set(7, 8, bit(8));
        for i in 0..8 {
            self.set(n - 1 - i, 8, bit(i))
        }
        for i in 8..15 {
            self.set(8, n - 15 + i, bit(i))
        }
        self.set(8, n - 8, true)
    }
    fn write(&mut self, words: &[u8]) {
        let n = self.width;
        let mut cursor = 0;
        let mut right = n - 1;
        let mut up = true;
        while right != 0 {
            if right == 6 {
                right = 5
            }
            for row in 0..n {
                let y = if up { n - 1 - row } else { row };
                for x in [right, right - 1] {
                    if let Module::Data(bit) = &mut self.grid[y * n + x] {
                        *bit = words
                            .get(cursor / 8)
                            .is_some_and(|b| b & (128 >> (cursor % 8)) != 0);
                        cursor += 1;
                    }
                }
            }
            up = !up;
            right = right.saturating_sub(2);
        }
        debug_assert_eq!(cursor / 8, words.len());
    }
    fn mask(&mut self, pattern: usize) {
        for (y, row) in self.grid.chunks_exact_mut(self.width).enumerate() {
            for (x, cell) in row.iter_mut().enumerate() {
                if let Module::Data(dark) = cell {
                    *dark ^= match pattern {
                        0 => (x + y) % 2 == 0,
                        1 => y % 2 == 0,
                        2 => x % 3 == 0,
                        3 => (x + y) % 3 == 0,
                        4 => (y / 2 + x / 3) % 2 == 0,
                        5 => x * y % 6 == 0,
                        6 => (x * y % 2 + x * y % 3) % 2 == 0,
                        _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
                    };
                }
            }
        }
    }
    fn cost(&self) -> usize {
        let n = self.width;
        let mut total = 0;
        for i in 0..n {
            total += penalty(self.grid[i * n..][..n].iter().copied().map(Module::dark), n);
            total += penalty(
                self.grid[i..].iter().step_by(n).copied().map(Module::dark),
                n,
            );
        }
        for row in self.grid.windows(2 * n).step_by(n) {
            for i in 1..n {
                let b = row[i].dark();
                if b == row[i - 1].dark() && b == row[n + i].dark() && b == row[n + i - 1].dark() {
                    total += 3
                }
            }
        }
        let dark = self.grid.iter().filter(|b| b.dark()).count();
        total + 10 * (((dark * 20).abs_diff(n * n * 10) - 1) / (n * n))
    }
    fn choose(&mut self, level: Level) {
        let mut best = (usize::MAX, 0);
        for pattern in 0..8 {
            self.mask(pattern);
            self.format(level, pattern);
            best = best.min((self.cost(), pattern));
            self.mask(pattern);
        }
        self.mask(best.1);
        self.format(level, best.1)
    }
}

fn penalty(bits: impl Iterator<Item = bool>, n: usize) -> usize {
    // QR side length is at most 177. The white quiet zone only counts
    // towards the finder-like ratio test, not runs of 5 or more modules.
    let mut runs = [0usize; 179];
    let mut current = 0;
    for dark in bits {
        if dark != (current % 2 == 1) {
            current += 1
        }
        runs[current] += 1;
    }
    if current % 2 == 1 {
        current += 1
    }
    let runs = &mut runs[..=current];
    let mut result = runs
        .iter()
        .filter(|n| **n >= 5)
        .map(|n| n - 2)
        .sum::<usize>();
    runs[0] += n;
    runs[current] += n;
    for group in runs.windows(7).step_by(2) {
        let unit = group[1];
        if group[2] == unit && group[3] == 3 * unit && group[4] == unit && group[5] == unit {
            result += 40 * usize::from(group[0] >= 4 * unit && group[6] >= unit);
            result += 40 * usize::from(group[6] >= 4 * unit && group[0] >= unit);
        }
    }
    result
}

pub(super) fn svg(value: &str, level: Level, pixels: usize) -> Option<String> {
    let plan = Plan::select(value.len(), level)?;
    let mut grid = Grid::new(plan.version);
    grid.write(&plan.interleave(value.as_bytes()));
    grid.choose(level);
    let edge = (grid.width + 2) * pixels;
    let mut result = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{edge}" height="{edge}"><rect fill="white" width="{edge}" height="{edge}"/><path fill="black" d=""#
    );
    for (i, cell) in grid.grid.iter().enumerate() {
        if cell.dark() {
            let x = (i % grid.width + 1) * pixels;
            let y = (i / grid.width + 1) * pixels;
            let _ = write!(result, "M{x},{y}h{pixels}v{pixels}h-{pixels}z");
        }
    }
    result.push_str(r#""/></svg>"#);
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    // Fingerprints of the complete SVG from both pinned uqr.js copies.
    // Input zero denotes the small button; others cover byte boundaries,
    // interleaved groups, mask choice and capacity failure at all levels.
    const CASES: &[(usize, [u32; 4])] = &[
        (0, [0x1dd8f0c9, 0x564029f2, 0x52ae6f76, 0x3d55aecf]),
        (1, [0x57e3c238, 0xc1bed7e5, 0x842e005f, 0xfe0d0cee]),
        (8, [0x1989d271, 0xd49119fe, 0xba4544a9, 0x6ed6b083]),
        (10, [0x171777fd, 0x336d1d94, 0x7cde6400, 0x3bbb3393]),
        (15, [0x9252dd27, 0xac09448e, 0x85aea2d4, 0x26f704ad]),
        (16, [0x2fd9edd8, 0x10c68e72, 0x76446bbf, 0x02ecf0f7]),
        (17, [0x97f20c6a, 0x44fb2808, 0x845748a5, 0x5e871850]),
        (18, [0x5d15c650, 0x7d866002, 0x94bc3f81, 0xde4aa32f]),
        (19, [0xb597e655, 0x173655f5, 0x096dff62, 0xcc3e1745]),
        (22, [0x31adc344, 0x09cf30c1, 0x1aacb134, 0x81cfb7f5]),
        (25, [0xbc0a243b, 0x2719a635, 0xc34be162, 0xbb8b60cb]),
        (30, [0x3ef1a920, 0x9bedc5b1, 0x5915bc70, 0x97bc2a19]),
        (36, [0x33be26bc, 0x50e8e44c, 0xdfe95bce, 0x0d448003]),
        (42, [0xecd78ed0, 0xbf800d3e, 0x30c12542, 0xc2de6df7]),
        (53, [0xc04db693, 0x86b65b98, 0xddd4518f, 0xa1d6258a]),
        (55, [0x6d77afa5, 0x6b3c58f2, 0xa60a1879, 0x68cdde13]),
        (60, [0xdb8461bf, 0xc2d5e773, 0x083ebb5a, 0x88bc9e9c]),
        (63, [0x7473ff9c, 0xe9ad2e5a, 0x24e8c2f5, 0x6af86186]),
        (70, [0xc33686c3, 0xe9a68ab4, 0x33641bc8, 0xcdde5a5d]),
        (83, [0xe908f913, 0x6ef8405a, 0xcd741f76, 0x7600d991]),
        (101, [0x79b52b91, 0xa68e5c96, 0xc783d227, 0xd56213f3]),
        (127, [0xcc25ad54, 0x0c112fc4, 0x09f8921b, 0xf10acbcf]),
        (148, [0x08fdcdad, 0x9b5c4ad9, 0xfea9d985, 0x4e79be12]),
        (160, [0xd3727444, 0x4fecdf8d, 0x828087e4, 0x4b2a24f4]),
        (196, [0x0c68bad5, 0xff2e17ab, 0xfdba2857, 0x4bb81375]),
        (220, [0x5ff41129, 0x9ab098d7, 0x1e1308e0, 0x34ccd50e]),
        (234, [0x00a7a96d, 0xf07e7710, 0x4b9a447c, 0xf0375023]),
        (245, [0x1d0e3c8f, 0x3eab76e1, 0x8c95a36f, 0x0b6a91d6]),
        (255, [0x8b7f6eeb, 0xc88dba06, 0xc81d6797, 0x92e263f5]),
        (256, [0x7ffec10f, 0xfa7e018a, 0xa2746320, 0x1c7b1632]),
        (257, [0xd8f0693c, 0x35f4d229, 0xb876bea9, 0x962aeb43]),
        (321, [0x67784369, 0x6bf574d0, 0x771f9e21, 0x60752efa]),
        (444, [0xd747fec3, 0x957ab9a1, 0x8f5bb7c8, 0x5701c2fe]),
        (620, [0x758dd009, 0xf0afe14c, 0x3c9d6ba8, 0x801c27ef]),
        (800, [0x8d0b5a68, 0x85b409eb, 0x1d71a45c, 0x2ca21ff4]),
        (950, [0xe245829c, 0x229edd7b, 0xf477541d, 0x16064ffe]),
        (1080, [0x4db2b60a, 0x691edef2, 0xa88c1547, 0xa8a8e05a]),
        (1250, [0x9cae513b, 0x79d62721, 0xcdf05099, 0x18e1b133]),
        (1540, [0xad02dae1, 0x281743e9, 0x2315e3f0, 0x811c9dc5]),
        (1818, [0x474ed985, 0x0b9d659a, 0x811c9dc5, 0x811c9dc5]),
        (2000, [0xf32c4c5b, 0xfa558242, 0x811c9dc5, 0x811c9dc5]),
        (2150, [0x4cbab0d1, 0x71db0b1f, 0x811c9dc5, 0x811c9dc5]),
        (2331, [0x4e67ae9e, 0xa7e25e49, 0x811c9dc5, 0x811c9dc5]),
        (2410, [0x7cdf5450, 0x811c9dc5, 0x811c9dc5, 0x811c9dc5]),
        (2800, [0x7c84aa4a, 0x811c9dc5, 0x811c9dc5, 0x811c9dc5]),
        (2953, [0xae1060c9, 0x811c9dc5, 0x811c9dc5, 0x811c9dc5]),
        (2954, [0x811c9dc5, 0x811c9dc5, 0x811c9dc5, 0x811c9dc5]),
    ];
    #[test]
    fn matches_both_luci_svg_oracles() {
        for &(n, expected) in CASES {
            let data = if n == 0 {
                "openwrt.org".into()
            } else {
                (0..n)
                    .map(|i| char::from(b'a' + (37 * i % 26) as u8))
                    .collect::<String>()
            };
            for (code, tag) in ["L", "M", "Q", "H"].into_iter().zip(expected) {
                let svg = svg(
                    &data,
                    Level::parse(code).unwrap(),
                    if n == 0 { 1 } else { 4 },
                )
                .unwrap_or_default();
                let actual = svg.bytes().fold(0x811c9dc5u32, |h, x| {
                    (h ^ u32::from(x)).wrapping_mul(0x01000193)
                });
                assert_eq!(actual, tag, "{n} {code}");
            }
        }
    }
}
