//! Exercise the real read_exact_at path on metadata-only, non-executable
//! temporary files. No module is ever submitted to an operating system.
use super::*;
use crate::kmod::{image, Applet, Log};
use std::fs::File;
use std::path::PathBuf;

struct Fixture {
    path: PathBuf,
    file: File,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("owrt-elf-{}-{name}", std::process::id()));
        let file = File::options()
            .create_new(true)
            .write(true)
            .open(&path)
            .unwrap();
        Self { path, file }
    }
    fn put(&self, data: &[u8]) {
        self.file.set_len(data.len() as u64).unwrap();
        self.file.write_all_at(data, 0).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn object() -> Vec<u8> {
    // ELF64 with a null header, section names and one metadata section.
    let mut bytes = vec![0; 256];
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16] = 1;
    bytes[40] = 64;
    bytes[58] = 64;
    bytes[60] = 3;
    bytes[62] = 1;
    let names = b"\0.modinfo\0";
    let info = b"depends=foo\0";
    bytes[128 + 24..128 + 32].copy_from_slice(&256_u64.to_le_bytes());
    bytes[128 + 32] = names.len() as u8;
    bytes[192] = 1;
    bytes[192 + 24..192 + 32].copy_from_slice(&(256 + names.len() as u64).to_le_bytes());
    bytes[192 + 32] = info.len() as u8;
    bytes.extend_from_slice(names);
    bytes.extend_from_slice(info);
    bytes
}

#[test]
fn every_prefix_and_single_bit_change_stays_bounded() {
    let f = Fixture::new("bits");
    let mut reader = Reader::default();
    let mut data = object();
    for cut in 0..data.len() {
        f.put(&data[..cut]);
        assert!(reader.read(&f.path).is_err(), "accepted prefix {cut}");
    }
    for index in 0..data.len() {
        for bit in 0..8 {
            data[index] ^= 1 << bit;
            f.put(&data);
            if let Ok((_, info)) = reader.read(&f.path) {
                assert_eq!(info.last(), Some(&0));
                assert!(data.windows(info.len()).any(|s| s == info));
            }
            data[index] ^= 1 << bit;
        }
    }
    f.put(&data);
    assert_eq!(reader.read(&f.path).unwrap().1, b"depends=foo\0");
}

#[test]
fn kernel_gets_all_original_bytes_and_changed_file_is_detected() {
    let mut data = object();
    data.extend_from_slice(b"opaque trailer\0\xff");
    let f = Fixture::new("unchanged");
    f.put(&data);
    let mut reader = Reader::default();
    let (prior, _) = reader.read(&f.path).unwrap();
    let log = Log {
        applet: Applet::Insmod,
        verbose: false,
    };
    assert_eq!(image(&f.path, Some(prior), &log).unwrap(), data);
    f.file.set_len(0).unwrap();
    assert!(prior.verify(&f.file).is_err());
    let other = Fixture::new("other");
    other.put(&data);
    assert!(prior.verify(&other.file).is_err());
}

#[test]
fn invalid_offsets_cannot_reuse_a_preceding_success() {
    let f = Fixture::new("overflow");
    let mut reader = Reader::default();
    for slot in [40, 128 + 24, 128 + 32, 192 + 24, 192 + 32] {
        let mut data = object();
        f.put(&data);
        assert!(reader.read(&f.path).is_ok());
        data[slot..slot + 8].fill(0xff);
        f.put(&data);
        assert!(reader.read(&f.path).is_err());
    }
}
