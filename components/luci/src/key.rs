//! LuCI catalog keys and the seed for stable UI colors use the same hash.
pub(crate) fn key(text: &str) -> u32 {
    // SuperFastHash, including the signed 8-bit tail of the LuCI wire format.
    let bytes = text.as_bytes();
    let mut hash = bytes.len() as u32;
    let (chunks, tail) = bytes.as_chunks::<4>();
    let half = |lo, hi| u32::from(u16::from_le_bytes([lo, hi]));
    let signed = |n: u8| i32::from(n as i8) as u32;
    for word in chunks {
        hash = hash.wrapping_add(half(word[0], word[1]));
        hash ^= (hash << 16) ^ (half(word[2], word[3]) << 11);
        hash = hash.wrapping_add(hash >> 11);
    }
    match *tail {
        [a, b, c] => {
            hash = hash.wrapping_add(half(a, b));
            hash ^= (hash << 16) ^ (signed(c) << 18);
            hash = hash.wrapping_add(hash >> 11);
        }
        [a, b] => {
            hash = hash.wrapping_add(half(a, b));
            hash ^= hash << 11;
            hash = hash.wrapping_add(hash >> 17);
        }
        [a] => {
            hash = hash.wrapping_add(signed(a));
            hash ^= hash << 10;
            hash = hash.wrapping_add(hash >> 1);
        }
        _ => {}
    }
    hash ^= hash << 3;
    hash = hash.wrapping_add(hash >> 5);
    hash ^= hash << 4;
    hash = hash.wrapping_add(hash >> 17);
    hash ^= hash << 25;
    hash.wrapping_add(hash >> 6)
}
