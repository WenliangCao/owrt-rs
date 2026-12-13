//! Resolves original evidence commits after the 2026-10-20 privacy rewrite.
//!
//! Only Git lookups are translated; source hashes and evidence IDs keep
//! naming the original commit.

use std::collections::BTreeSet;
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
    ensure!(
        lines
            .next()
            .unwrap_or("")
            .split_whitespace()
            .eq(["old", "new"]),
        "invalid privacy commit-map header"
    );
    let valid = |id: &str| is_hex(id, 40) && id.bytes().any(|byte| byte != b'0');
    let mut result = commit;
    // With the checked-in order, equal fixed-width IDs must be adjacent.
    // A cheap pass avoids storing every ID. Still accept unsorted maps.
    let ordered = lines.clone().map(str::trim_start).is_sorted();
    let mut previous = None;
    let mut seen = BTreeSet::new();
    for line in lines {
        // Split at the fixed-width ID only if it ends on a character boundary.
        let (old, rest) = line.trim().split_at_checked(40).unwrap_or_default();
        let new = rest.trim_start();
        ensure!(
            new.len() < rest.len() && valid(old) && valid(new),
            "invalid privacy commit-map entry"
        );
        ensure!(
            if ordered {
                previous.replace(old) != Some(old)
            } else {
                seen.insert(old)
            },
            "duplicate privacy commit-map entry"
        );
        if old == commit {
            result = new;
        }
    }
    Ok(result.to_owned())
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
