//! Read only the ELF header, section table, section names and .modinfo.
//! There is no borrowed file mapping: a concurrent truncate is an I/O
//! failure, not a SIGBUS. The kernel alone decides whether an image can load.
use super::{regular, Snapshot, LIMIT};
use std::io::{self, ErrorKind};
use std::os::unix::fs::FileExt;
use std::path::Path;

const BAD: ErrorKind = ErrorKind::InvalidData;
const IDENT_LEN: usize = 16;

#[derive(Clone, Copy, Debug)]
enum Class {
    Elf32,
    Elf64,
}

fn number(bytes: &[u8], at: usize, width: usize) -> io::Result<usize> {
    let mut word = [0; 8];
    word[..width].copy_from_slice(bytes.get(at..at + width).ok_or(BAD)?);
    Ok(usize::from_le_bytes(word))
}

impl Class {
    /// Linux ELF32/ELF64 section headers, little-endian LP64 targets.
    fn table(self, h: &[u8]) -> io::Result<(usize, usize, usize)> {
        let (at, width, entry) = match self {
            Self::Elf32 => (32, 4, 46),
            Self::Elf64 => (40, 8, 58),
        };
        let stride = number(h, entry, 2)?;
        let count = number(h, entry + 2, 2)?;
        let names = number(h, entry + 4, 2)?;
        if stride != self.stride() || names == 0 || names >= count {
            return Err(BAD.into());
        }
        Ok((number(h, at, width)?, stride * count, names * stride))
    }

    fn stride(self) -> usize {
        match self {
            Self::Elf32 => 40,
            Self::Elf64 => 64,
        }
    }

    fn section(self, sh: &[u8]) -> io::Result<(usize, usize)> {
        let (at, width) = match self {
            Self::Elf32 => (16, 4),
            Self::Elf64 => (24, 8),
        };
        Ok((number(sh, at, width)?, number(sh, at + width, width)?))
    }
}

/// A single reusable buffer for the whole catalog. The two tables must
/// coexist only until the desired section's position is known.
#[derive(Default)]
pub(super) struct Reader {
    tables: Vec<u8>,
    info: Vec<u8>,
}

fn read_at(
    file: &std::fs::File,
    length: usize,
    dst: &mut Vec<u8>,
    at: usize,
    size: usize,
) -> io::Result<()> {
    if size > LIMIT || at.checked_add(size).is_none_or(|end| end > length) {
        return Err(BAD.into());
    }
    dst.clear();
    dst.try_reserve_exact(size)
        .map_err(|_| ErrorKind::OutOfMemory)?;
    dst.resize(size, 0);
    file.read_exact_at(dst, at as u64)
}

impl Reader {
    pub(super) fn read(&mut self, path: &Path) -> io::Result<(Snapshot, &[u8])> {
        let (file, snapshot) = regular(path)?;
        let length = snapshot.size;
        let mut header = [0; 64];
        file.read_exact_at(&mut header, 0)?;
        if &header[..4] != b"\x7fELF"
            || header[5] != 1
            || header[6] != 1
            || number(&header, IDENT_LEN, 2)? != 1
        // ET_REL
        {
            return Err(BAD.into());
        }
        let class = match header[4] {
            1 => Class::Elf32,
            2 => Class::Elf64,
            _ => return Err(BAD.into()),
        };
        let (at, size, names) = class.table(&header)?;
        read_at(&file, length, &mut self.tables, at, size)?;
        let (at, size) = class.section(&self.tables[names..])?;
        read_at(&file, length, &mut self.info, at, size)?;
        for section in self.tables.chunks_exact(class.stride()) {
            let at = number(section, 0, 4)?;
            if self
                .info
                .get(at..)
                .is_some_and(|s| s.starts_with(b".modinfo\0"))
            {
                let (at, size) = class.section(section)?;
                read_at(&file, length, &mut self.info, at, size)?;
                if self.info.last() != Some(&0) {
                    return Err(BAD.into());
                }
                return Ok((snapshot, &self.info));
            }
        }
        Err(BAD.into())
    }
}

#[cfg(test)]
#[path = "elf_tests.rs"]
mod tests;
