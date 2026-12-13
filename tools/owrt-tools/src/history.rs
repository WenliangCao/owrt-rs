//! Resolves original evidence commits after the 2026-10-20 privacy rewrite.
//!
//! Only Git lookups are translated; source hashes and evidence IDs keep
//! naming the original commit.

use std::collections::BTreeMap;
use std::path::Path;

use crate::util::{self, ensure, is_hex, Result};

const COMMIT_MAP: &str = "docs/history/commit-map-20261020.txt";

pub fn resolve_commit(repo: &Path, commit: &str) -> Result<String> {
    ensure!(
        is_hex(commit, 40),
        "source commit must be a full lowercase SHA1"
    );
    let text = util::read_text(&repo.join(COMMIT_MAP))?;
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap_or("").split_whitespace().collect();
    ensure!(
        header == ["old", "new"],
        "invalid privacy commit-map header"
    );
    let mut mapping = BTreeMap::new();
    for line in lines {
        let fields: Vec<&str> = line.split_whitespace().collect();
        ensure!(
            fields.len() == 2
                && fields
                    .iter()
                    .all(|field| is_hex(field, 40) && *field != "0".repeat(40)),
            "invalid privacy commit-map entry"
        );
        ensure!(
            mapping.insert(fields[0], fields[1]).is_none(),
            "duplicate privacy commit-map entry"
        );
    }
    Ok(mapping
        .get(commit)
        .map_or(commit, |sanitized| sanitized)
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    #[test]
    fn resolves_one_commit_but_validates_the_whole_map() {
        let repo = TempDir::new("history");
        let map = repo.path().join(COMMIT_MAP);
        std::fs::create_dir_all(map.parent().unwrap()).unwrap();
        let (old, new, other) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
        let lookup = |data: String, commit: &str| {
            std::fs::write(&map, data).unwrap();
            resolve_commit(repo.path(), commit)
        };
        let one = format!("old new\n{old} {new}\n");
        assert_eq!(lookup(one.clone(), &old).unwrap(), new);
        assert_eq!(lookup(one.clone(), &other).unwrap(), other);
        assert!(lookup(one.clone(), "abc").is_err());
        // Unsorted old IDs and shared targets are valid. Whitespace is Unicode.
        let unsorted = format!("old\tnew\r\n {other}\t{new}\n\u{2003}{old}\u{3000}{new} \n");
        assert_eq!(lookup(unsorted.clone(), &old).unwrap(), new);
        for data in [
            format!("{one}{old} {other}"),
            format!("{unsorted}{other} {old}\ninvalid"),
        ] {
            assert_eq!(
                lookup(data, &old).unwrap_err().to_string(),
                "duplicate privacy commit-map entry"
            );
        }
        for row in [
            format!("{other} {}", "0".repeat(40)),
            format!("{other}{new}"),
            format!("{other} {new} extra"),
            format!("{}é {new}", &other[..39]),
        ] {
            assert_eq!(
                lookup(format!("{one}{row}"), &old).unwrap_err().to_string(),
                "invalid privacy commit-map entry"
            );
        }
        assert_eq!(
            lookup(format!("new old\n{old} {new}"), &old)
                .unwrap_err()
                .to_string(),
            "invalid privacy commit-map header"
        );
    }
}
