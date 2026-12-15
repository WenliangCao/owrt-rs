//! LuCI LMO data compatibility. Read the big-endian index in place and never
//! execute the embedded plural expression. Catalogues are data, not Lua.

use crate::config::valid_language;
use owrt_ubus::json::Json;
use std::{fs, io::Read};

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

fn number(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

struct Lmo {
    data: Vec<u8>,
    index: usize,
}
impl Lmo {
    fn parse(mut data: Vec<u8>) -> Option<Self> {
        let end = data.len().checked_sub(4)?;
        let index = number(&data[end..]) as usize;
        data.truncate(end);
        let rows = data.get(index..)?;
        if !rows.len().is_multiple_of(16)
            || !rows
                .as_chunks::<16>()
                .0
                .iter()
                .map(|r| number(r))
                .is_sorted()
        {
            return None;
        }
        Some(Self { data, index })
    }
    fn value(&self, row: &[u8]) -> Option<&str> {
        let start = number(&row[8..]) as usize;
        let size = number(&row[12..]) as usize;
        std::str::from_utf8(
            self.data
                .get(..self.index)?
                .get(start..start.checked_add(size)?)?,
        )
        .ok()
    }
    fn lookup(&self, id: u32) -> Option<&str> {
        let (rows, _) = self.data[self.index..].as_chunks::<16>();
        let i = rows.binary_search_by_key(&id, |row| number(row)).ok()?;
        self.value(&rows[i])
    }
}

pub struct Catalog {
    pub lang: String,
    tables: Vec<Lmo>,
}

impl Catalog {
    pub fn read(lang: String) -> Self {
        let mut tables = Vec::new();
        if valid_language(&lang)
            && let Ok(files) = fs::read_dir("/usr/lib/lua/luci/i18n")
        {
            let suffix = format!(".{lang}.lmo");
            let mut names = files
                .flatten()
                .filter(|f| f.file_name().to_string_lossy().ends_with(&suffix))
                .map(|f| f.path())
                .collect::<Vec<_>>();
            names.sort();
            let mut remaining = 1 << 20;
            for name in names {
                let Ok(input) = fs::File::open(name) else {
                    continue;
                };
                let mut bytes = Vec::new();
                if input.take(remaining + 1).read_to_end(&mut bytes).is_err()
                    || bytes.len() as u64 > remaining
                {
                    break;
                }
                remaining -= bytes.len() as u64;
                if let Some(table) = Lmo::parse(bytes) {
                    tables.push(table);
                }
            }
        }
        Self { lang, tables }
    }

    pub fn tr<'a>(&'a self, text: &'a str) -> &'a str {
        // The LuCI browser hashes a trimmed msgid but keeps the original
        // text on a miss (notably the verdict map separator " or ").
        let id = key(text.trim());
        self.tables
            .iter()
            .find_map(|table| table.lookup(id))
            .unwrap_or(text)
    }

    pub fn context<'a>(&'a self, text: &'a str, context: &str) -> &'a str {
        let id = key(&format!("{context}\u{1}{text}"));
        self.tables
            .iter()
            .find_map(|table| table.lookup(id))
            .unwrap_or(text)
    }

    /// Match the installed en and zh-cn catalogues without evaluating
    /// their plural expressions as code.
    pub fn plural<'a>(&'a self, count: usize, singular: &'a str, plural: &'a str) -> &'a str {
        self.plural_context(count, singular, plural, "")
    }

    pub fn plural_context<'a>(
        &'a self,
        count: usize,
        singular: &'a str,
        plural: &'a str,
        context: &str,
    ) -> &'a str {
        let one_form = self
            .tables
            .iter()
            .any(|t| t.lookup(0) == Some("nplurals=1; plural=0;"));
        let index = usize::from(!one_form && count != 1);
        let id = if context.is_empty() {
            key(&format!("{singular}\u{2}{index}"))
        } else {
            key(&format!("{context}\u{1}{singular}\u{2}{index}"))
        };
        self.tables
            .iter()
            .find_map(|table| table.lookup(id))
            .unwrap_or(if index == 0 { singular } else { plural })
    }

    pub fn translations(&self) -> String {
        use std::fmt::Write;
        let mut out = String::from("window.TR={");
        for table in &self.tables {
            for row in table.data[table.index..].as_chunks::<16>().0 {
                if let Some(value) = table.value(row) {
                    let _ = write!(
                        out,
                        "\"{:08x}\":{},",
                        number(row),
                        Json::Str(value.into()).to_compact()
                    );
                }
            }
        }
        out.push_str("};");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_cannot_expose_trailer_or_another_entry() {
        let mut bytes = b"okay".to_vec();
        for n in [key("Test"), 1, 0, 4, 4] {
            bytes.extend_from_slice(&n.to_be_bytes());
        }
        assert_eq!(
            Lmo::parse(bytes.clone()).unwrap().lookup(key("Test")),
            Some("okay")
        );
        bytes[19] = 5;
        assert_eq!(Lmo::parse(bytes.clone()).unwrap().lookup(key("Test")), None);
        bytes[23] = 255;
        assert!(Lmo::parse(bytes).is_none());
        for len in 0..4 {
            assert!(Lmo::parse(vec![0; len]).is_none());
        }
    }
}
