// SPDX-License-Identifier: GPL-2.0-only
use super::*;

#[test]
fn nonzero_sequence_and_flags() {
    let mut seq = Sequence::default();
    assert_eq!(seq.issue(false), 0);
    for n in 1..=u16::MAX {
        assert_eq!(seq.issue(true), n);
        assert_eq!(seq.issue(false), 0);
    }
    assert_eq!(seq.issue(true), 1);
    let request = header(1, 6, 0x2345, 0x123);
    assert_eq!(&request[..8], &[0, 6, 0x23, 1, 0x45, 0x23, 6, 0]);
    assert!(request[8..].iter().all(|&x| x == 0));
    assert_eq!(header(9, 14, 0, 33)[6], 0);
    assert_eq!(header(1, 14, 0, 33)[6], 4);
}

#[test]
fn every_header_length() {
    let mut bytes = [0; FRAME + 1];
    for size in 0..=bytes.len() {
        bytes[1] = 1;
        bytes[2..4].copy_from_slice(&(size as u16).to_le_bytes());
        let result = parse(&bytes[..size]);
        assert_eq!(result.is_some(), (32..=1504).contains(&size));
        if let Some(Event::Log(payload)) = result {
            assert_eq!(payload.len(), size - 32);
        }
        bytes[2] ^= 1;
        assert!(parse(&bytes[..size]).is_none());
    }
    for len in 0..=u16::MAX {
        bytes[2..4].copy_from_slice(&len.to_le_bytes());
        assert_eq!(parse(&bytes[..40]).is_some(), len == 40);
    }
    bytes[2..4].copy_from_slice(&40u16.to_le_bytes());
    bytes[0] = 1;
    assert!(parse(&bytes[..40]).is_none());
}

#[test]
fn reply_timeout_duplicate_and_unrelated_event() {
    let mut pending = Reply {
        expected: 0,
        stats: false,
        len: 0,
        bytes: [0; FRAME - HEADER],
    };
    pending.arm(5, RXCNT_INFO);
    assert!(!pending.accept(0, &[]));
    assert!(!pending.accept(4, &[]));
    assert!(!pending.accept(5, &[0; FRAME]));
    assert!(pending.accept(5, &[1, 2, 3]));
    assert!(!pending.accept(5, &[4]));
    assert_eq!(pending.finish(), [1, 2, 3]);
    pending.arm(6, 1);
    assert!(pending.finish().is_empty());
    assert!(!pending.accept(6, &[]));
    pending.arm(7, 1);
    assert!(pending.accept(7, &[9; 301]));
    assert!(pending.finish().is_empty());
    let mut frame = [0; 48];
    frame[1] = 3;
    frame[2] = 48;
    frame[4] = 99;
    frame[6] = 1;
    assert!(matches!(parse(&frame), Some(Event::Response(99, bytes)) if bytes.len() == 16));
    frame[6] = 0;
    assert!(matches!(parse(&frame), Some(Event::RxStats(bytes)) if bytes.len() == 16));
    frame[1] = 2;
    assert!(matches!(parse(&frame), Some(Event::Profile(bytes)) if bytes.len() == 16));
}

#[test]
fn unaligned_counts_and_incomplete_records() {
    let mut payload = [0; 128];
    for n in 0..=7u32 {
        payload[1..5].copy_from_slice(&n.to_le_bytes());
        for end in 1..=128 {
            let got = stats(&payload[1..end]);
            assert_eq!(
                got.len(),
                if end >= 5 + 20 * n as usize {
                    n as usize
                } else {
                    0
                }
            );
        }
    }
    payload[1..5].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(stats(&payload[1..]).is_empty());
    payload[5] = 8;
    assert_eq!(
        profiles(&payload[1..32]).collect::<Vec<_>>(),
        [[u32::MAX, 8, 0, 0]]
    );
}

const ILM: Window = Window {
    start: 0x151e0000,
    size: 0x8000,
};
const EMI: Window = Window {
    start: 0x47d80000,
    size: 0x40000,
};
const DATA: Window = Window {
    start: 0x47dc0000,
    size: 0x240000,
};

#[test]
fn firmware_preflight() {
    let mut fw = [0u8; 9 + 36 + 3 * 40 + 36];
    fw[..9].copy_from_slice(b"abcdefghi");
    for (i, dest) in [ILM, EMI, DATA].into_iter().enumerate() {
        let base = 45 + i * 40;
        fw[base + 16..base + 20].copy_from_slice(&dest.start.to_le_bytes());
        fw[base + 20] = 3;
    }
    fw[167] = 3;
    let valid = Image::decode(&fw, ILM, EMI, DATA).unwrap();
    assert_eq!(valid.ilm, b"abc");
    assert_eq!(valid.emi, b"def");
    assert_eq!(valid.data.unwrap(), b"ghi");
    assert_eq!(valid.trailer[2], 3);
    for i in 0..fw.len() {
        assert!(Image::decode(&fw[..i], ILM, EMI, DATA).is_none());
    }
    for i in [0, 1, 2, 4, 255] {
        let mut corrupt = fw;
        corrupt[167] = i;
        assert!(Image::decode(&corrupt, ILM, EMI, DATA).is_none());
    }
    for base in [45, 85, 125] {
        for length in [0u32, 40, 1 << 23, u32::MAX] {
            let mut corrupt = fw;
            corrupt[base + 20..base + 24].copy_from_slice(&length.to_le_bytes());
            assert!(Image::decode(&corrupt, ILM, EMI, DATA).is_none());
        }
        for destination in [0u32, 0x15194050, u32::MAX] {
            let mut corrupt = fw;
            corrupt[base + 16..base + 20].copy_from_slice(&destination.to_le_bytes());
            assert!(Image::decode(&corrupt, ILM, EMI, DATA).is_none());
        }
    }
    let mut duplicate = fw;
    duplicate[141..145].copy_from_slice(&ILM.start.to_le_bytes());
    assert!(Image::decode(&duplicate, ILM, EMI, DATA).is_none());
    // MT7988 has no DATA entry in its two WO images.
    fw[127] = 2;
    assert!(
        Image::decode(&fw[..161], ILM, EMI, DATA)
            .unwrap()
            .data
            .is_none()
    );
}

#[test]
#[ignore = "requires stock image extracted by run.sh"]
fn stock_firmware() {
    let image = std::fs::read(std::env::var_os("WO_IMAGE").unwrap()).unwrap();
    let fw = Image::decode(&image, ILM, EMI, DATA).unwrap();
    assert_eq!(fw.ilm.len(), 22_112);
    assert_eq!(fw.emi.len(), 86_960);
    assert_eq!(fw.data.unwrap().len(), 2_345_040);
    assert_eq!(&fw.trailer[7..17], b"DEV_000000");
}

#[test]
#[ignore = "requires the five released WO images extracted by firmware.sh"]
fn shared_data_and_per_radio_windows() {
    let dir = std::path::PathBuf::from(std::env::var_os("WO_IMAGES").unwrap());
    let ax = std::fs::read(dir.join("mt7981_wo.bin")).unwrap();
    let reference = Image::decode(&ax, ILM, EMI, DATA).unwrap();
    let common = reference.data.unwrap();
    assert_eq!(
        ax.len() - reference.ilm.len() - reference.emi.len() - common.len(),
        36 + 3 * REGION + TRAILER
    );
    for (soc, stride, emi, data, size) in [
        (7986, 0x10000, 0x4fd00000, 0x4fd80000, 0x240000),
        (7988, 0x100000, 0x4f600000, 0x4f700000, 0x800000),
    ] {
        for index in 0..=1 {
            let bytes = std::fs::read(dir.join(format!("mt{soc}_wo_{index}.bin"))).unwrap();
            let image = Image::decode(
                &bytes,
                Window {
                    start: ILM.start + index * stride,
                    ..ILM
                },
                Window {
                    start: emi + index * EMI.size,
                    ..EMI
                },
                Window { start: data, size },
            )
            .unwrap();
            let (count, shared) = if soc == 7986 {
                assert!(image.data == Some(common));
                (3, common.len())
            } else {
                assert!(image.data.is_none());
                (2, 0)
            };
            assert_eq!(
                bytes.len() - image.ilm.len() - image.emi.len() - shared,
                36 + count * REGION + TRAILER
            );
        }
    }
}
