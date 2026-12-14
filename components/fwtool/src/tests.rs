//! Independent wire checks. Use a bit-at-a-time definition, not the writer,
//! to construct records for the reader, including future types and versions.
extern crate std;

use crate::Error;
use crate::crc::Tables;
use crate::format::{BLOCK, Kind, find};
use std::vec::Vec;

fn crc(mut state: u32, input: &[u8]) -> u32 {
    for &byte in input {
        state ^= u32::from(byte);
        for _ in 0..8 {
            state = if state & 1 == 0 {
                state >> 1
            } else {
                (state >> 1) ^ 0xedb8_8320
            };
        }
    }
    state
}

fn attach(image: &mut Vec<u8>, ty: u8, data: &[u8]) {
    image.extend(data);
    let sum = crc(!0, image);
    image.extend(b"FWx0");
    image.extend(sum.to_be_bytes());
    image.extend([ty, 0, 0, 0]);
    image.extend((16 + data.len() as u32).to_be_bytes());
}

#[test]
fn upstream_vectors_and_arbitrary_split() {
    // tests/test-crc32.c prints cpu_to_be32 on the little-endian fixture
    // host. Its array initializers set only byte zero; quick_fox includes NUL.
    let tables = Tables::new();
    for (length, first, expected) in [
        (32, 0xff, 0x44f33105u32),
        (32768, 0x7f, 0x3726dda7),
        (1024, 1, 0xbea1dbe8),
        (256, 0, 0xa77a69f2),
    ] {
        let mut data = std::vec![0;length];
        data[0] = first;
        assert_eq!(tables.update(!0, &data), expected.swap_bytes());
    }
    let fox = b"The quick brown fox jumps over the lazy dog and then walks away.\0";
    for i in 0..=fox.len() {
        let prefix = tables.update(!0, &fox[..i]);
        assert_eq!(prefix, crc(!0, &fox[..i]));
        let result = tables.update(prefix, &fox[i..]);
        assert_eq!(result, 0x7c7180f2u32.swap_bytes());
        assert_eq!(tables.rewind(result, &fox[i..]), prefix);
    }
}

#[test]
fn inverse_high_byte_is_a_permutation_and_round_trips() {
    let tables = Tables::new();
    let mut seen = [false; 256];
    for index in 0..=255 {
        let top = (tables.update(index, &[0]) >> 24) as usize;
        assert!(!seen[top]);
        seen[top] = true;
        for byte in 0..=255 {
            for high in [0, 0xff_ffff, 0x36_4bad] {
                let initial = (high << 8) | index;
                let next = crc(initial, &[byte]);
                assert_eq!(tables.rewind(next, &[byte]), initial);
            }
        }
    }
}

#[test]
fn sealed_bytes_and_one_byte_lookahead() {
    for (kind, maximum) in [(Kind::Signature, 1024), (Kind::Metadata, 30720)] {
        let tables = Tables::new();
        let mut block = [0xff; BLOCK];
        assert_eq!(kind.input(&mut block).len(), maximum + 1);
        for n in [0, 1, 17, maximum - 1, maximum] {
            kind.input(&mut block)[..n].fill(0xa6);
            let mut wire = b"firmware".to_vec();
            let mut payload = Vec::new();
            if kind == Kind::Metadata {
                payload.extend([0; 8]);
            }
            payload.extend(std::iter::repeat_n(0xa6, n));
            attach(&mut wire, u8::from(kind == Kind::Metadata), &payload);
            let mut pending = kind.stage(&mut block, n).unwrap();
            pending.scratch().fill(0xf5);
            let sealed = pending.seal(&tables, crc(!0, b"firmware"));
            assert_eq!(sealed, &wire[8..]);
        }
        for n in [maximum + 1, usize::MAX] {
            assert!(matches!(kind.stage(&mut block, n), Err(Error::Size)));
        }
    }
}

#[test]
fn all_short_length_words_and_u32_edges_are_bounded() {
    let mut original = b"image".to_vec();
    attach(&mut original, 0, &[0x74; 33]);
    let tables = Tables::new();
    let end = original.len();
    for length in (0..=65535u32).chain([0x7fff_ffff, 0x8000_0000, 0xffff_fff0, u32::MAX]) {
        original[end - 4..].copy_from_slice(&length.to_be_bytes());
        match find(&original, Kind::Signature, &tables, !0) {
            Ok(hit) => {
                // In FWx0 the outer length is not covered by its own CRC!
                // Any in-range split is syntactically valid, not authenticated.
                assert!((16..end).contains(&(length as usize)));
                let split = end - length as usize;
                assert_eq!(hit.retained, &original[..split]);
                assert_eq!(hit.payload, &original[split..end - 16]);
            }
            Err(miss) => {
                assert!(!(16..end).contains(&(length as usize)));
                assert!(matches!(miss.reason, Error::Data | Error::Size));
            }
        }
    }
}

#[test]
fn integrity_scope_and_version_barriers() {
    let tables = Tables::new();
    let mut image = b"firmware".to_vec();
    attach(&mut image, 1, b"\0\0\0\0\x01\x02\x03\x04meta");
    let signed = image.clone();
    attach(&mut image, 0, b"signature");
    for i in 0..image.len() - 12 {
        let mut corrupt = image.clone();
        corrupt[i] ^= 0x20;
        assert!(find(&corrupt, Kind::Metadata, &tables, !0).is_err());
    }
    // A valid outer CRC does not validate earlier records.
    let mut bad = signed.clone();
    bad[0] ^= 1;
    attach(&mut bad, 0, b"opaque");
    assert!(matches!(find(&bad,Kind::Metadata,&tables,!0), Err(m) if m.reason==Error::Crc));
    assert!(find(&bad, Kind::Signature, &tables, !0).is_ok());

    // Header flags and trailer padding are opaque; versions and types are not.
    let mut future = image.clone();
    attach(&mut future, 1, b"\0\0\0\x01\0\0\0\0future");
    attach(&mut future, 17, b"not a signature");
    assert!(
        matches!(find(&future,Kind::Signature,&tables,!0), Err(m) if m.reason==Error::NoSignature)
    );
    assert!(matches!(find(&future,Kind::Metadata,&tables,!0), Ok(m) if m.payload==b"meta"));
    for n in 0..8 {
        let mut short = signed.clone();
        attach(&mut short, 1, &[0; 8][..n]);
        assert!(matches!(find(&short,Kind::Metadata,&tables,!0),Err(m) if m.reason==Error::Size));
    }
}

#[test]
fn generated_chains_respect_the_nearest_metadata_barrier() {
    let tables = Tables::new();
    let mut state = 0x613bf425u32;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as u8
    };
    for _ in 0..2048 {
        let mut wire = b"prefix-plus-some-firmware".to_vec();
        let mut selected = [None, None];
        for _ in 0..1 + next() % 9 {
            let at = wire.len();
            let payload: Vec<u8> = (0..next() % 67).map(|_| next()).collect();
            match next() % 4 {
                0 => {
                    attach(&mut wire, 0, &payload);
                    selected[0] = Some((at, payload));
                }
                1 => {
                    attach(&mut wire, 1, &[&[0; 8][..], &payload].concat());
                    selected = [None, Some((at, payload))];
                }
                2 => {
                    attach(&mut wire, 1, &[&[42; 8][..], &payload].concat());
                    selected[0] = None;
                }
                _ => attach(&mut wire, 255, &payload),
            }
        }
        for (i, kind) in [Kind::Signature, Kind::Metadata].into_iter().enumerate() {
            let result = find(&wire[6..], kind, &tables, crc(!0, &wire[..6])).ok();
            let expected = selected[i]
                .as_ref()
                .map(|(at, payload)| (&wire[6..*at], payload.as_slice()));
            assert_eq!(result.map(|m| (m.retained, m.payload)), expected);
        }
    }
}

#[test]
fn seeded_fuzz_truncated_and_damaged_tails() {
    // All generated prefix bytes are below ASCII 'F', so there is no
    // earlier FWx0 to fall back to. Exercise both raw and structured tails.
    let tables = Tables::new();
    let mut seed = 0xb7711e5du32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 24) as u8
    };
    for trial in 0..8192 {
        let mut wire: Vec<_> = (0..=next()).map(|_| next() & 63).collect();
        let kind = if trial % 2 == 0 {
            Kind::Signature
        } else {
            Kind::Metadata
        };
        assert!(find(&wire, kind, &tables, !0).is_err());
        let mark = wire.len();
        let mut body: Vec<_> = (0..next()).map(|_| next() & 63).collect();
        if kind == Kind::Metadata {
            body.splice(..0, [0; 8]);
        }
        attach(&mut wire, u8::from(kind == Kind::Metadata), &body);
        let covered = wire.len() - 16;
        let prefix = usize::from(next()) % mark;
        let initial = crc(!0, &wire[..prefix]);
        assert!(find(&wire[prefix..], kind, &tables, initial).is_ok());
        let cut = usize::from(next()) % 16 + 1;
        assert!(find(&wire[prefix..wire.len() - cut], kind, &tables, initial).is_err());
        let offset = prefix + usize::from(next()) % (covered - prefix);
        wire[offset] ^= 1 << (next() % 8);
        assert!(
            matches!(find(&wire[prefix..],kind,&tables,initial),Err(m) if m.reason==Error::Crc)
        );
    }
}

#[test]
fn every_lane_and_byte_matches_the_bitwise_definition() {
    // All four-byte combinations follow by GF(2) linearity. Also verify the
    // scalar steps used by final unaligned tails, independently of rewind.
    let tables = Tables::new();
    for b in 0..=u8::MAX {
        assert_eq!(tables.update(0, &[b]), crc(0, &[b]));
        for lane in 0..4 {
            let mut input = [0; 4];
            input[lane] = b;
            assert_eq!(tables.update(0, &input), crc(0, &input));
            assert_eq!(
                tables.update(u32::from_le_bytes(input), &[0; 4]),
                crc(0, &input)
            );
        }
    }
}
