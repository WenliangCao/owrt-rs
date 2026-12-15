//! LuCI LMO data compatibility. Read the big-endian index in place and never
//! execute the embedded plural expression. Catalogues are data, not Lua.

use crate::config::valid_language;
use owrt_ubus::json::Json;
use std::{borrow::Cow, fs, io::Read};

pub(crate) use crate::key::key;

/// cbi.js trimws: trim the edges, then collapse only space, LF and tab.
/// This normalization affects lookup keys, never untranslated output.
fn msgid(text: &str) -> Cow<'_, str> {
    let s = text.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace());
    if !s.contains(['\t', '\n']) && !s.contains("  ") {
        return Cow::Borrowed(s);
    }
    let mut result = String::with_capacity(s.len());
    for word in s.split([' ', '\t', '\n']).filter(|word| !word.is_empty()) {
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(word);
    }
    Cow::Owned(result)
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
        let id = key(&msgid(text));
        // LMO index zero contains plural metadata, not visible text.
        if id == 0 {
            return text;
        }
        self.tables
            .iter()
            .find_map(|table| table.lookup(id))
            .unwrap_or(text)
    }

    pub fn context<'a>(&'a self, text: &'a str, context: &str) -> &'a str {
        let id = key(&format!("{}\u{1}{}", msgid(context), msgid(text)));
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
            key(&format!("{}\u{2}{index}", msgid(singular)))
        } else {
            key(&format!(
                "{}\u{1}{}\u{2}{index}",
                msgid(context),
                msgid(singular)
            ))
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
    fn lookup_keys_collapse_ascii_runs_without_eating_internal_nonbreaking_spaces() {
        assert_eq!(msgid(" \u{feff}.  If\tyou\n\nask  "), ". If you ask");
        assert_eq!(msgid("A\u{a0}B\rC"), "A\u{a0}B\rC");
        assert_eq!(msgid(" \t\n"), "");
        assert!(matches!(msgid(" or "), Cow::Borrowed("or")));
    }
    #[test]
    fn empty_labels_do_not_render_the_catalogue_header() {
        let mut bytes = b"nplurals=1; plural=0;".to_vec();
        let length = bytes.len() as u32;
        for n in [0, 1, 0, length, length] {
            bytes.extend_from_slice(&n.to_be_bytes());
        }
        let catalog = Catalog {
            lang: "zh-cn".to_owned(),
            tables: vec![Lmo::parse(bytes).unwrap()],
        };
        assert_eq!(catalog.tr(""), "");
        assert_eq!(catalog.tr(" \t "), " \t ");
        assert_eq!(catalog.plural(2, "one", "many"), "one");
    }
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
