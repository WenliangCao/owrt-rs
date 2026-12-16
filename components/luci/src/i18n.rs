//! LuCI LMO data compatibility. Read the big-endian index in place and never
//! execute the embedded plural expression. Catalogues are data, not Lua.

use crate::config::valid_language;
use owrt_ubus::json::Json;
use std::{borrow::Cow, fs, io::Read, path::Path};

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
        Self::read_from(lang, Path::new("/usr/lib/lua/luci/i18n"))
    }

    fn read_from(lang: String, directory: &Path) -> Self {
        let paths = fs::read_dir(directory)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path());
        Self::read_paths(lang, paths)
    }

    fn read_paths(lang: String, files: impl IntoIterator<Item = std::path::PathBuf>) -> Self {
        let mut tables = Vec::new();
        if valid_language(&lang) {
            let suffix = format!(".{lang}.lmo");
            let mut remaining = 1 << 20;
            for path in files {
                if !path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().ends_with(&suffix))
                {
                    continue;
                }
                let Ok(input) = fs::File::open(path) else {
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
            // LuCI's loader prepends each archive as it reads the directory.
            // This order affects lookup precedence and the browser's stream.
            tables.reverse();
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
    fn original_catalogue_precedes_in_reverse_directory_order() {
        let mut dir = std::env::temp_dir();
        dir.push(format!(
            "owrt-luci-i18n-order-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let id = key("Ordinary menu fixture");
        for name in ["z", "a", "m"] {
            let mut payload = name.as_bytes().to_vec();
            for number in [id, 1, 0, 1, 1] {
                payload.extend_from_slice(&number.to_be_bytes());
            }
            fs::write(dir.join(format!("{name}.zh-cn.lmo")), payload).unwrap();
        }
        fs::write(dir.join("ignore.en.lmo"), [0; 4]).unwrap();
        let scan = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter_map(|name| name.strip_suffix(".zh-cn.lmo").map(str::to_owned))
            .collect::<Vec<_>>();
        let catalog = Catalog::read_from("zh-cn".to_owned(), &dir);
        // A test filesystem can happen to enumerate in reverse alphabetical
        // order. Also pin a stream where alphabetic sorting selects wrong.
        let explicit = Catalog::read_paths(
            "zh-cn".to_owned(),
            ["a", "m", "z"].map(|name| dir.join(format!("{name}.zh-cn.lmo"))),
        );
        assert_eq!(explicit.tr("Ordinary menu fixture"), "z");
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(scan.len(), 3);
        assert_eq!(catalog.tr("Ordinary menu fixture"), scan.last().unwrap());
        let mut expected = String::from("window.TR={");
        use std::fmt::Write as _;
        for label in scan.iter().rev() {
            write!(expected, "\"{id:08x}\":\"{label}\",").unwrap();
        }
        expected.push_str("};");
        assert_eq!(catalog.translations(), expected);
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
