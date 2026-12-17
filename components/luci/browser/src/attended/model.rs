//! The installed application compares branch strings and revision counts,
//! not semver. The provider's change list is ordered and can be chained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Candidate {
    pub version: String,
    pub revision: Option<String>,
    pub installed: bool,
}

pub(super) fn revision(raw: &str) -> Option<u64> {
    raw.strip_prefix('r')?.split('-').next()?.parse().ok()
}

pub(super) fn branch(version: &str) -> String {
    version
        .strip_suffix("-SNAPSHOT")
        .unwrap_or(version)
        .split('.')
        .take(2)
        .collect::<Vec<_>>()
        .join(".")
}

pub(super) fn segment(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-+~".contains(&c))
}

pub(super) fn path(s: &str) -> bool {
    s.split('/').all(segment)
}

pub(super) fn candidates(
    current: &str,
    local: &str,
    advanced: bool,
    mut latest: Vec<String>,
    remote: Option<&str>,
) -> Option<Vec<Candidate>> {
    let mut result = Vec::new();
    if current.ends_with("SNAPSHOT") {
        let remote = remote?;
        if revision(remote)? > revision(local)? {
            result.push(Candidate {
                version: current.to_owned(),
                revision: Some(remote.to_owned()),
                installed: false,
            });
        }
    } else {
        let wanted = branch(current);
        latest.sort_unstable();
        for version in latest.into_iter().rev() {
            if version == current {
                break;
            }
            if !segment(&version) {
                return None;
            }
            let hit = branch(&version) == wanted;
            result.push(Candidate {
                version,
                revision: None,
                installed: false,
            });
            if hit {
                break;
            }
        }
    }
    if advanced {
        result.push(Candidate {
            version: current.to_owned(),
            revision: Some(local.to_owned()),
            installed: true,
        });
    }
    result.reverse();
    Some(result)
}

pub(super) fn change(
    packages: &mut Vec<String>,
    source: &str,
    target: Option<&str>,
    since: u64,
    at: u64,
) {
    if since <= at
        && let Some(index) = packages.iter().position(|name| name == source)
    {
        if let Some(next) = target.filter(|s| !s.is_empty()) {
            packages[index] = next.to_owned();
        } else {
            packages.remove(index);
        }
    }
}

pub(super) fn matches_image(target: &str, efi: bool, kind: &str) -> bool {
    if ["armsr", "loongarch", "x86"]
        .iter()
        .any(|prefix| target.starts_with(prefix))
    {
        kind == if efi { "combined-efi" } else { "combined" }
    } else {
        matches!(kind, "sysupgrade" | "combined")
    }
}

pub(super) fn progress(status: &str) -> Option<(u8, &'static str)> {
    Some(match status {
        "init" => (0, "init"),
        "container_setup" => (10, "setup"),
        "validate_revision" => (20, "validate-revision"),
        "validate_manifest" => (30, "validate-manifest"),
        "calculate_packages_hash" => (40, "hash"),
        "building_image" => (50, "build"),
        "signing_images" => (95, "sign"),
        "done" => (100, "done"),
        "failed" => (100, "failed"),
        "download_imagebuilder" => (20, "download-builder"),
        "unpack_imagebuilder" => (40, "unpack-builder"),
        _ => return None,
    })
}

pub(super) fn checksum(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_branch_cutoff_and_installed_sort_including_the_tenth_release() {
        let v = candidates(
            "25.12.6",
            "r4-new",
            true,
            ["25.12.10", "26.04.0", "25.12.7", "24.10.9"]
                .map(String::from)
                .to_vec(),
            None,
        )
        .unwrap();
        assert_eq!(
            v.iter().map(|x| x.version.as_str()).collect::<Vec<_>>(),
            ["25.12.6", "25.12.7", "26.04.0"]
        );
        assert!(v[0].installed);
        assert!(
            candidates("25.12.6", "r2", false, vec!["25.12.6".into()], None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn snapshot_search_uses_revision_not_lexical_order() {
        for (v, n) in [("r9-a", 0), ("r10-b", 0), ("r100-new", 1)] {
            let found = candidates("SNAPSHOT", "r10-old", false, vec![], Some(v)).unwrap();
            assert_eq!(found.len(), n);
        }
        assert!(candidates("SNAPSHOT", "r1", false, vec![], Some("bad")).is_none());
        assert_eq!(branch("25.12-SNAPSHOT"), "25.12");
        assert_eq!(branch("SNAPSHOT"), "SNAPSHOT");
    }

    #[test]
    fn migrations_are_ordered_thresholded_and_change_only_the_first_match() {
        let mut p = vec!["old".to_string(), "old".to_string(), "next".to_string()];
        change(&mut p, "old", Some("other"), 11, 10);
        change(&mut p, "old", Some("renamed"), 10, 10);
        change(&mut p, "renamed", None, 10, 10);
        assert_eq!(p, ["old", "next"]);
    }

    #[test]
    fn only_expected_image_kinds_are_accepted() {
        for target in ["x86/64", "armsr/armv8", "loongarch/64"] {
            assert!(matches_image(target, true, "combined-efi"));
            assert!(!matches_image(target, true, "combined"));
            assert!(matches_image(target, false, "combined"));
            assert!(!matches_image(target, false, "sysupgrade"));
        }
        assert!(matches_image("mediatek/filogic", false, "sysupgrade"));
        assert!(!matches_image("mediatek/filogic", false, "factory"));
        assert!(!matches_image("mediatek/filogic", false, "combined-efi"));
    }

    #[test]
    fn remote_segments_cannot_change_the_origin_or_leave_the_store() {
        assert!(path("test/ax3000t.bin"));
        for bad in [
            "",
            "a//b",
            "../bin",
            "a/./bin",
            "%2e%2e",
            "test\\x",
            "file?key",
            "https://other",
        ] {
            assert!(!path(bad));
        }
        assert!(checksum(&"Af".repeat(32)));
        assert!(!checksum(&"00".repeat(31)));
        assert!(!checksum(&"z".repeat(64)));
    }
}
