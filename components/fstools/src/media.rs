//! Bounded recognition, not a filesystem implementation. The kernel
//! validates the actual filesystem. A signature is never erase permission.
use crate::{invalid, require};
use std::io;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Ubifs,
    Jffs2,
    Ext4,
    F2fs,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ubifs => "ubifs",
            Self::Jffs2 => "jffs2",
            Self::Ext4 => "ext4",
            Self::F2fs => "f2fs",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Filesystem {
    pub kind: Kind,
    pub uuid: Option<u128>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Probe {
    Recognized(Filesystem),
    ErasedHeader,
    LegacyMark,
    Snapshot,
    Upgrade,
    Unknown,
}

impl Probe {
    fn identified(kind: Kind, id: &[u8]) -> Self {
        let uuid = id
            .try_into()
            .ok()
            .map(u128::from_be_bytes)
            .filter(|value| !matches!(*value, 0 | u128::MAX));
        Self::Recognized(Filesystem { kind, uuid })
    }
}

// From Linux fs/ubifs/ubifs-media.h (little-endian ubifs_sb_node).
// UUID starts after the common header and time_gran, not at a generic
// block superblock offset. Missing UUID prevents reset, not ordinary mount.
pub(crate) fn ubi(head: &[u8; 124]) -> Probe {
    if head.iter().all(|&b| b == 0xff) {
        Probe::ErasedHeader
    } else if head[..4] == 0x0610_1831u32.to_le_bytes()
        && head[16..20] == 4096u32.to_le_bytes()
        && head[20] == 6
    {
        Probe::identified(Kind::Ubifs, &head[108..124])
    } else {
        Probe::Unknown
    }
}

// A little-endian Linux jffs2_unknown_node header. In particular, a
// cleanmarker is not just the two-byte magic. Check length and the common
// 8-byte header CRC before allowing the kernel to inspect an existing fs.
// This is the raw Linux CRC seed (0), not zlib's complemented checksum.
pub(crate) fn mtd(mut head: [u8; 12], erase_size: u64) -> Probe {
    if head == [0xff; 12] {
        return Probe::ErasedHeader;
    }
    if head[..4] == [0xde, 0xad, 0xc0, 0xde] {
        return Probe::LegacyMark;
    }
    if &head[..4] == b"OWRT" {
        return Probe::Snapshot;
    }
    let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    if head[..2] != [0x85, 0x19] || !(12..=erase_size).contains(&u64::from(size)) {
        return Probe::Unknown;
    }
    // As in Linux fs/jffs2/scan.c, the on-flash ACCURATE flag can have
    // been cleared after the node was written.
    head[3] |= 0x20;
    let mut crc = 0u32;
    for byte in &head[..8] {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ ((crc & 1) * 0xedb8_8320);
        }
    }
    if head[8..] == crc.to_le_bytes() {
        Probe::identified(Kind::Jffs2, &[])
    } else {
        Probe::Unknown
    }
}

// Linux ext4_super_block.s_magic + s_uuid; f2fs_super_block.magic + uuid.
pub(crate) fn block(head: &[u8; 1152]) -> Probe {
    let sb = &head[1024..];
    if head[..4] == [0xde, 0xad, 0xc0, 0xde] {
        Probe::LegacyMark
    } else if head[..3] == [0x1f, 0x8b, 8] {
        Probe::Upgrade
    } else if sb[..4] == 0xf2f5_2010u32.to_le_bytes() {
        Probe::identified(Kind::F2fs, &sb[108..124])
    } else if sb[56..58] == [0x53, 0xef] {
        Probe::identified(Kind::Ext4, &sb[104..120])
    } else {
        Probe::Unknown
    }
}

pub(crate) fn tail(head: &[u8; 1152], fs: &str, size: u64) -> io::Result<Option<u64>> {
    let bad = || invalid("invalid root filesystem extent");
    let end = match fs {
        "squashfs" if &head[..4] == b"hsqs" => {
            u64::from_le_bytes(head[40..48].try_into().map_err(|_| bad())?)
        }
        "erofs" if head[1024..1028] == 0xe0f5_e1e2u32.to_le_bytes() => {
            let shift = head[1024 + 12];
            require((9..=16).contains(&shift), "invalid erofs block size")?;
            let blocks = u32::from_le_bytes(head[1060..1064].try_into().map_err(|_| bad())?);
            u64::from(blocks) << shift
        }
        _ => return Ok(None),
    };
    require(end > 0 && end <= size, "rootfs beyond device")?;
    let offset = end.checked_next_multiple_of(65536).ok_or_else(bad)?;
    Ok((size.saturating_sub(offset) >= 4096).then_some(offset))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambiguous_header_is_not_a_blank_device() {
        let mut raw = [0xff; 124];
        assert_eq!(ubi(&raw), Probe::ErasedHeader);
        for i in 0..raw.len() {
            raw[i] = 0xfe;
            assert_eq!(ubi(&raw), Probe::Unknown);
            raw[i] = 0xff;
        }
        raw[..4].copy_from_slice(&0x0610_1831u32.to_le_bytes());
        raw[16..20].copy_from_slice(&4096u32.to_le_bytes());
        assert_eq!(ubi(&raw), Probe::Unknown);
        raw[20] = 6;
        assert_eq!(
            ubi(&raw),
            Probe::Recognized(Filesystem {
                kind: Kind::Ubifs,
                uuid: None
            })
        );
        raw[108..124].copy_from_slice(&123u128.to_be_bytes());
        assert_eq!(
            ubi(&raw),
            Probe::Recognized(Filesystem {
                kind: Kind::Ubifs,
                uuid: Some(123)
            })
        );
    }

    #[test]
    fn markers_and_metadata() {
        let mut h = [0xff; 12];
        assert_eq!(mtd(h, 131072), Probe::ErasedHeader);
        h[..4].copy_from_slice(b"OWRT");
        assert_eq!(mtd(h, 131072), Probe::Snapshot);
        h[..4].copy_from_slice(&[0xde, 0xad, 0xc0, 0xde]);
        assert_eq!(mtd(h, 131072), Probe::LegacyMark);
        // Observed on the actual 6.12 JFFS2 guest, beginning at PEB 60;
        // the first 60 were blank even with an initialized upperdir.
        let marker = [0x85, 0x19, 3, 0x20, 12, 0, 0, 0, 0xb1, 0xb0, 0x1e, 0xe4];
        assert!(matches!(mtd(marker, 131072), Probe::Recognized(_)));
        for i in 0..96 {
            let mut changed = marker;
            changed[i / 8] ^= 1 << (i % 8);
            assert_eq!(
                matches!(mtd(changed, 131072), Probe::Recognized(_)),
                i == 29
            );
        }
        let mut raw = [0; 1152];
        raw[1080..1082].copy_from_slice(&[0x53, 0xef]);
        assert_eq!(
            block(&raw),
            Probe::Recognized(Filesystem {
                kind: Kind::Ext4,
                uuid: None
            })
        );
        raw[1024..1028].copy_from_slice(&[0x10, 0x20, 0xf5, 0xf2]);
        raw[1132..1148].copy_from_slice(&456u128.to_be_bytes());
        assert_eq!(
            block(&raw),
            Probe::Recognized(Filesystem {
                kind: Kind::F2fs,
                uuid: Some(456)
            })
        );
        raw[..4].copy_from_slice(&[0x1f, 0x8b, 8, 0]);
        assert_eq!(block(&raw), Probe::Upgrade);
    }

    #[test]
    fn no_loop_can_point_inside_the_read_only_image() -> io::Result<()> {
        let mut raw = [0; 1152];
        raw[..4].copy_from_slice(b"hsqs");
        for end in 1u64..=131072 {
            raw[40..48].copy_from_slice(&end.to_le_bytes());
            let offset = tail(&raw, "squashfs", 196608)?.expect("space for tail");
            assert!(offset >= end && offset - end < 65536 && offset % 65536 == 0);
        }
        raw[40..48].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(tail(&raw, "squashfs", u64::MAX).is_err());
        raw[1024..1028].copy_from_slice(&[0xe2, 0xe1, 0xf5, 0xe0]);
        raw[1060] = 17;
        raw[1036] = 12;
        assert_eq!(tail(&raw, "erofs", 200000)?, Some(131072));
        raw[1036] = 255;
        assert!(tail(&raw, "erofs", 200000).is_err());
        Ok(())
    }
}
