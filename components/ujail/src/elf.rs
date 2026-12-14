//! Bounded ELF and shebang dependency discovery. Read only the header, program
//! table, dynamic tags and referenced strings. Never mmap a mutable host file.
use crate::{Result, bad, policy::absolute};
use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::{ffi::OsStrExt, fs::FileExt};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub enum Dependency {
    Interpreter(PathBuf),
    Library(PathBuf),
}

fn offset(base: u64, delta: u64) -> Result<u64> {
    base.checked_add(delta)
        .ok_or_else(|| bad("ELF offset overflow"))
}

struct Image<F> {
    size: u64,
    read: F,
}
impl<F: Fn(u64, &mut [u8]) -> Result<()>> Image<F> {
    fn block(&self, at: u64, n: u64, limit: u64) -> Result<Vec<u8>> {
        if n > limit || offset(at, n)? > self.size {
            return Err(bad("invalid ELF segment"));
        }
        let mut bytes = vec![0; n as usize];
        (self.read)(at, &mut bytes)?;
        Ok(bytes)
    }
    fn dependencies(&self) -> Result<Vec<Dependency>> {
        let mut header = [0u8; 256];
        let n = self.size.min(header.len() as u64) as usize;
        let h = &mut header[..n];
        if n < 4 {
            return Ok(Vec::new());
        }
        (self.read)(0, h)?;
        if let Some(line) = h.strip_prefix(b"#!") {
            let raw = line
                .split(u8::is_ascii_whitespace)
                .find(|p| !p.is_empty())
                .ok_or_else(|| bad("no script interpreter"))?;
            if !line.ends_with(b"\n") && line.ends_with(raw) && n == 256 {
                return Err(bad("long interpreter"));
            }
            return Ok(vec![interpreter(raw)?]);
        }
        if !h.starts_with(b"\x7fELF") {
            return Ok(Vec::new());
        }
        if n < 52 || h[5] != 1 || h[6] != 1 {
            return Err(bad("not a supported little-endian ELF"));
        }
        let (word, phoff, entsize, count) = match h[4] {
            1 => (4, number(h, 28, 4), number(h, 42, 2), number(h, 44, 2)),
            2 if n >= 64 => (8, number(h, 32, 8), number(h, 54, 2), number(h, 56, 2)),
            _ => return Err(bad("bad ELF class")),
        };
        if !matches!(number(h, 16, 2), 2 | 3) {
            return Ok(Vec::new());
        } // data, e.g. ET_REL
        if entsize != if word == 4 { 32 } else { 56 } || count == 0 {
            return Err(bad("bad program header"));
        }
        let ph = self.block(phoff, entsize * count, 64 * 1024)?;
        let mut deps = Vec::new();
        let mut dynamic = None;
        let mut loads = Vec::new();
        for row in ph.chunks_exact(entsize as usize) {
            let file = number(row, word, word);
            let va = number(row, 2 * word, word);
            let len = number(row, 4 * word, word);
            match number(row, 0, 4) {
                1 => loads.push((va, file, len)),
                2 if dynamic.is_none() => dynamic = Some((file, len)),
                2 => return Err(bad("multiple dynamic segments")),
                3 if deps.is_empty() => {
                    let bytes = self.block(file, len, 4096)?;
                    let name = bytes
                        .strip_suffix(&[0])
                        .ok_or_else(|| bad("unterminated interpreter"))?;
                    deps.push(interpreter(name)?);
                }
                3 => return Err(bad("multiple interpreters")),
                _ => (),
            }
        }
        let Some((at, len)) = dynamic else {
            return Ok(deps);
        };
        let table = self.block(at, len, 64 * 1024)?;
        let mut names = Vec::new();
        let (mut va, mut size, mut end) = (None, None, false);
        for row in table.chunks_exact(2 * word) {
            let value = number(row, word, word);
            match number(row, 0, word) {
                0 => {
                    end = true;
                    break;
                }
                1 if names.len() < 256 => names.push(value),
                1 => return Err(bad("dependency limit")),
                5 if va.is_none() => va = Some(value),
                10 if size.is_none() => size = Some(value),
                5 | 10 => return Err(bad("ambiguous dynamic string table")),
                _ => (),
            }
        }
        if !end {
            return Err(bad("unterminated dynamic table"));
        }
        if names.is_empty() {
            return Ok(deps);
        }
        let (Some(va), Some(size)) = (va, size) else {
            return Err(bad("no dynamic strings"));
        };
        let mut addresses = loads.iter().filter_map(|&(base, file, len)| {
            let delta = va.checked_sub(base)?;
            (delta.checked_add(size)? <= len)
                .then(|| file.checked_add(delta))
                .flatten()
        });
        let file = addresses
            .next()
            .ok_or_else(|| bad("unmapped string table"))?;
        if addresses.any(|address| address != file) {
            return Err(bad("ambiguous string address"));
        }
        if offset(file, size)? > self.size {
            return Err(bad("truncated string table"));
        }
        // The dynamic string table may be orders of magnitude larger than
        // the needed SONAMEs. Bound traffic by actual imports, not exports.
        let mut buf = [0; 256];
        for name in names {
            let available = size.checked_sub(name).ok_or_else(|| bad("library index"))?;
            let tail = &mut buf[..available.min(256) as usize];
            (self.read)(offset(file, name)?, tail)?;
            let n = tail
                .iter()
                .position(|c| *c == 0)
                .ok_or_else(|| bad("library name"))?;
            let name = &tail[..n];
            if name.is_empty() || name.contains(&b'/') || name == b"." || name == b".." {
                return Err(bad("unsafe soname"));
            }
            deps.push(Dependency::Library(OsStr::from_bytes(name).into()));
        }
        Ok(deps)
    }
}

// Callers have checked fixed field offsets by class and exact row size.
fn number(row: &[u8], start: usize, width: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes[..width].copy_from_slice(&row[start..start + width]);
    u64::from_le_bytes(bytes)
}
fn interpreter(bytes: &[u8]) -> Result<Dependency> {
    if bytes.contains(&0) {
        return Err(bad("interpreter contains NUL"));
    }
    Ok(Dependency::Interpreter(absolute(Path::new(
        OsStr::from_bytes(bytes),
    ))?))
}

pub fn inspect(file: &File) -> Result<Vec<Dependency>> {
    Image {
        size: file.metadata()?.len(),
        read: |at, buf: &mut [u8]| file.read_exact_at(buf, at),
    }
    .dependencies()
}

#[cfg(test)]
mod tests {
    use super::*;
    // Independent host-only check against section-stripped public release ELFs.
    // The full-system ramdisk does not contain readelf or the firmware tree.
    #[test]
    #[ignore = "requires UJAIL_LAB_REF and GNU readelf"]
    fn release_dependencies() {
        let mut todo = vec![PathBuf::from(std::env::var_os("UJAIL_LAB_REF").unwrap())];
        let (mut files, mut deps) = (0, 0);
        while let Some(dir) = todo.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    todo.push(entry.path());
                }
                if !kind.is_file() || entry.metadata().unwrap().len() < 4 {
                    continue;
                }
                let file = File::open(entry.path()).unwrap();
                let mut magic = [0; 4];
                file.read_exact_at(&mut magic, 0).unwrap();
                if magic != *b"\x7fELF" {
                    continue;
                }
                let output = std::process::Command::new("readelf")
                    .env("LC_ALL", "C")
                    .arg("-W")
                    .arg("-ld")
                    .arg(entry.path())
                    .output()
                    .unwrap();
                assert!(output.status.success(), "{:?}", entry.path());
                let text = std::str::from_utf8(&output.stdout).unwrap();
                let mut expected = Vec::new();
                for line in text.lines() {
                    if let Some((_, name)) = line.split_once("[Requesting program interpreter: ") {
                        expected.push(Dependency::Interpreter(
                            name.strip_suffix(']').unwrap().into(),
                        ));
                    } else if line.contains("(NEEDED)") {
                        let name = line.split_once('[').unwrap().1.strip_suffix(']').unwrap();
                        expected.push(Dependency::Library(name.into()));
                    }
                }
                assert_eq!(inspect(&file).unwrap(), expected, "{:?}", entry.path());
                files += 1;
                deps += expected.len();
            }
        }
        println!("ELF_DIFF {files} {deps}");
        assert_eq!(files, 173);
    }
    fn decode(b: &[u8]) -> Result<Vec<Dependency>> {
        Image {
            size: b.len() as u64,
            read: |at: u64, out: &mut [u8]| {
                out.copy_from_slice(&b[at as usize..at as usize + out.len()]);
                Ok(())
            },
        }
        .dependencies()
    }
    fn fixture(w: usize) -> Vec<u8> {
        let mut bytes = vec![0; 432];
        bytes[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        bytes[4] = if w == 4 { 1 } else { 2 };
        let mut put = |at: usize, n: u64, len: usize| {
            bytes[at..at + len].copy_from_slice(&n.to_le_bytes()[..len])
        };
        put(16, 3, 2);
        let (index, entry) = if w == 4 { (42, 32) } else { (54, 56) };
        put(index, entry as u64, 2);
        put(index + 2, 3, 2);
        put(24 + w, 64, w);
        for (i, (kind, off, va, len)) in [(3, 240, 0, 8), (2, 256, 0, 64), (1, 384, 0x2000, 48)]
            .into_iter()
            .enumerate()
        {
            let p = 64 + i * entry;
            put(p, kind, 4);
            put(p + w, off, w);
            put(p + 2 * w, va, w);
            put(p + 4 * w, len, w);
        }
        for (i, v) in [1, 1, 5, 0x2010, 10, 16, 0, 0].into_iter().enumerate() {
            put(256 + w * i, v, w);
        }
        bytes[240..248].copy_from_slice(b"/lib/ld\0");
        bytes[401..408].copy_from_slice(b"libc.so");
        bytes
    }
    #[test]
    fn both_classes_non_flat_virtual_address_and_every_truncation() {
        for w in [4, 8] {
            let bytes = fixture(w);
            assert_eq!(
                decode(&bytes).unwrap(),
                [
                    Dependency::Interpreter("/lib/ld".into()),
                    Dependency::Library("libc.so".into())
                ]
            );
            for i in 4..416 {
                assert!(decode(&bytes[..i]).is_err(), "width {w}, offset {i}");
            }
            for start in 0..bytes.len() {
                for delta in [1, 4, 0x80, 0xff] {
                    let mut b = bytes.clone();
                    b[start] ^= delta;
                    let _ = decode(&b);
                }
            }
        }
    }
    #[test]
    fn script_and_rejections() {
        assert_eq!(
            decode(b"#! /bin/sh -e\n").unwrap(),
            [Dependency::Interpreter("/bin/sh".into())]
        );
        assert!(decode(b"#!relative\n").is_err());
        let mut b = fixture(8);
        b[264..272].fill(0xff);
        assert!(decode(&b).is_err());
        let mut b = fixture(4);
        b[401] = b'/';
        assert!(decode(&b).is_err());
    }
}
