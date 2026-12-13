//! Benign, offline documents using locally administered MACs and RFC 5737.
pub(super) fn temp(name: &str) -> std::path::PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("udhcpc-{name}-{}-{unique}", std::process::id()));
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    dir
}

use super::wire::{Link, Xid};

pub(super) const LINK: Link = Link {
    index: 7,
    mac: [2, 0, 0, 0, 0, 7],
};
pub(super) const WAN: [u8; 4] = [192, 0, 2, 100];
pub(super) const SERVER: [u8; 4] = [192, 0, 2, 1];
pub(super) const ID: Xid = Xid([1, 2, 3, 4]);

pub(super) fn tlv(out: &mut Vec<u8>, code: u8, value: &[u8]) {
    out.extend([code, u8::try_from(value.len()).unwrap()]);
    out.extend_from_slice(value);
}

pub(super) fn reply(kind: u8, ip: [u8; 4], server: Option<[u8; 4]>, lease: Option<u32>) -> Vec<u8> {
    let mut body = vec![0; 240];
    body[..3].copy_from_slice(&[2, 1, 6]);
    body[4..8].copy_from_slice(&ID.0);
    body[16..20].copy_from_slice(&ip);
    body[28..34].copy_from_slice(&LINK.mac);
    body[236..240].copy_from_slice(&[99, 130, 83, 99]);
    tlv(&mut body, 53, &[kind]);
    if let Some(server) = server {
        tlv(&mut body, 54, &server);
    }
    if let Some(lease) = lease {
        tlv(&mut body, 51, &lease.to_be_bytes());
    }
    body.push(255);
    body
}

pub(super) fn rich_ack() -> Vec<u8> {
    let mut data = reply(5, WAN, Some(SERVER), Some(60));
    data.pop();
    data[20..24].copy_from_slice(&[192, 0, 2, 9]);
    data[24..28].copy_from_slice(&[192, 0, 2, 2]);
    data[44..48].copy_from_slice(b"boot");
    data[108..113].copy_from_slice(b"image");
    tlv(&mut data, 1, &[255, 255, 255, 0]);
    tlv(&mut data, 2, &(-3600i32).to_be_bytes());
    tlv(&mut data, 3, &[192, 0, 2, 1, 198, 51, 100, 1]);
    tlv(&mut data, 4, &[192, 0, 2, 5]);
    tlv(&mut data, 6, &[192, 0, 2, 53]);
    tlv(&mut data, 12, b"edge");
    tlv(&mut data, 15, b"example.test extra.test");
    tlv(&mut data, 28, &[192, 0, 2, 255]);
    tlv(&mut data, 42, &[192, 0, 2, 123]);
    tlv(&mut data, 56, b"lease granted");
    tlv(&mut data, 119, b"\x07example\x04test\0\x03lab\xc0\x00");
    tlv(
        &mut data,
        121,
        &[0, 192, 0, 2, 1, 24, 198, 51, 100, 192, 0, 2, 3],
    );
    tlv(&mut data, 249, &[25, 203, 0, 113, 128, 192, 0, 2, 4]);
    tlv(
        &mut data,
        212,
        &[
            0, 32, 0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 192, 0, 2, 6,
        ],
    );
    tlv(&mut data, 6, &[198, 51, 100, 53]);
    data.push(255);
    data
}
