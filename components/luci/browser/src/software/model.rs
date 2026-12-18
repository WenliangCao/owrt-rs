//! Inventory belongs to the current page load, not to the router CGI.
//! Keep the original table's two different definitions of "upgrade".
use crate::value::Value;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Debug)]
pub(super) struct Package {
    pub name: String,
    pub version: String,
    pub description: String,
    pub download: i64,
    pub unpacked: i64,
    pub installed: bool,
    pub depends: Vec<String>,
    provides: Vec<String>,
}

impl Package {
    pub fn size(&self) -> i64 {
        if self.unpacked > 0 {
            self.unpacked
        } else {
            self.download
        }
    }
    fn apk(item: Value) -> Option<Self> {
        let text = |k: &str| item.get(k).0.as_string().unwrap_or_default();
        let list = |k: &str| {
            item.get(k)
                .items()
                .filter_map(|v| v.0.as_string())
                .collect()
        };
        let name = text("name");
        if name.is_empty() {
            return None;
        }
        // APK's installed-size is not the installsize field used by the
        // existing page. The dialog shows the compressed file size.
        Some(Self {
            name,
            version: text("version"),
            description: text("description"),
            download: item.get("file-size").number().max(0.) as i64,
            unpacked: item.get("installsize").number().max(0.) as i64,
            installed: item
                .get("status")
                .items()
                .any(|v| v.0.as_string().as_deref() == Some("installed")),
            depends: list("depends"),
            provides: list("provides"),
        })
    }
    fn set(&mut self, key: &str, value: String) {
        let words = || {
            value
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
                .collect()
        };
        match key {
            "package" => self.name = value,
            "version" => self.version = value,
            "description" => self.description = value,
            "size" => self.download = value.parse().unwrap_or(0),
            "installed-size" => self.unpacked = value.parse().unwrap_or(0),
            "status" => self.installed = value.split_whitespace().nth(2) == Some("installed"),
            "depends" => self.depends = words(),
            "provides" => self.provides = words(),
            _ => {}
        }
    }
}

#[derive(Default, Debug)]
pub(super) struct Index {
    entries: Vec<Package>,
    by_name: BTreeMap<String, usize>,
    providers: BTreeMap<String, Vec<usize>>,
}
impl Index {
    pub fn get(&self, name: &str) -> Option<&Package> {
        self.by_name.get(name).map(|&i| &self.entries[i])
    }
    pub fn named(&self) -> impl Iterator<Item = (usize, &Package)> {
        self.by_name.values().map(|&i| (i, &self.entries[i]))
    }
    pub fn at(&self, i: usize) -> &Package {
        &self.entries[i]
    }
    pub fn providers(&self, name: &str) -> impl Iterator<Item = &Package> {
        self.providers
            .get(name)
            .into_iter()
            .flatten()
            .map(|&i| &self.entries[i])
    }
    fn insert(&mut self, p: Package, apk: bool) {
        if p.name.is_empty() {
            return;
        }
        let i = self.entries.len();
        self.by_name.insert(p.name.clone(), i);
        for raw in std::iter::once(&p.name).chain(&p.provides) {
            let key = if apk {
                raw.split('=').next().unwrap_or(raw)
            } else {
                raw
            };
            let ids = self.providers.entry(key.to_owned()).or_default();
            if ids.last() != Some(&i) && (apk || raw != &p.name || ids.is_empty()) {
                ids.push(i);
            }
        }
        self.entries.push(p);
    }
    pub fn parse(text: &str) -> Option<Self> {
        let mut result = Self::default();
        if text.trim_start().starts_with('[') {
            let parsed = Value(js_sys::JSON::parse(text).ok()?);
            for record in parsed.items() {
                result.insert(Package::apk(record)?, true);
            }
        } else {
            let mut p = Package::default();
            let mut field: Option<(String, String)> = None;
            for line in text.lines().chain(std::iter::once("")) {
                if line.starts_with(char::is_whitespace)
                    && let Some((_, value)) = field.as_mut()
                {
                    value.push('\n');
                    value.push_str(line.trim());
                    continue;
                }
                if let Some((k, v)) = field.take() {
                    p.set(&k, v);
                }
                if line.trim().is_empty() {
                    result.insert(std::mem::take(&mut p), false);
                } else if let Some((k, v)) = line.split_once(':') {
                    field = Some((k.trim().to_ascii_lowercase(), v.trim().to_owned()));
                } else {
                    return None;
                }
            }
        }
        Some(result)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Tab {
    Available,
    Installed,
    Updates,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Filter {
    Language,
    All,
    None,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Install,
    Remove,
    Upgrade,
    Present,
}
#[derive(Default)]
pub(super) struct Database {
    pub available: Index,
    pub installed: Index,
    languages: BTreeSet<String>,
}
fn luci(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix("luci-")?.split_once('-')
}
impl Database {
    pub fn new(available: Index, installed: Index) -> Self {
        let languages = std::iter::once("en")
            .chain(
                installed
                    .by_name
                    .keys()
                    .filter_map(|n| n.strip_prefix("luci-i18n-base-")),
            )
            .map(str::to_owned)
            .collect();
        Self {
            available,
            installed,
            languages,
        }
    }
    pub fn index(&self, tab: Tab) -> &Index {
        if tab == Tab::Available {
            &self.available
        } else {
            &self.installed
        }
    }
    pub fn visible(&self, name: &str, filter: Filter) -> bool {
        let Some(suffix) = name.strip_prefix("luci-i18n-") else {
            return true;
        };
        match filter {
            Filter::None => false,
            Filter::All => true,
            Filter::Language => {
                suffix.starts_with("base-")
                    || self
                        .languages
                        .iter()
                        .any(|l| suffix.strip_suffix(l).is_some_and(|s| s.ends_with('-')))
            }
        }
    }
    pub fn suggestions(&self, name: &str) -> Vec<String> {
        let Some((kind, tail)) = luci(name) else {
            return vec![];
        };
        let base = if kind == "i18n" {
            let Some(lang) = tail.strip_prefix("base-") else {
                return vec![];
            };
            Some((
                lang,
                self.installed
                    .by_name
                    .keys()
                    .filter_map(|n| luci(n))
                    .filter_map(|(t, b)| (t != "i18n").then_some(b))
                    .collect::<BTreeSet<_>>(),
            ))
        } else {
            None
        };
        self.available
            .entries
            .iter()
            .filter_map(|pkg| {
                let raw = pkg.name.strip_prefix("luci-i18n-")?;
                let matches = match &base {
                    Some((lang, names)) => raw
                        .strip_suffix(lang)
                        .and_then(|s| s.strip_suffix('-'))
                        .is_some_and(|s| names.contains(s)),
                    None => raw
                        .strip_prefix(tail)
                        .and_then(|s| s.strip_prefix('-'))
                        .is_some_and(|l| self.languages.contains(l)),
                };
                (matches && pkg.name != name).then(|| pkg.name.clone())
            })
            .collect()
    }
    pub fn action(&self, tab: Tab, pkg: &Package) -> Option<Action> {
        match tab {
            Tab::Available => Some(match self.installed.get(&pkg.name) {
                Some(i) if i.installed && i.version == pkg.version => Action::Present,
                Some(i) if i.installed => Action::Upgrade,
                _ => Action::Install,
            }),
            Tab::Installed => pkg.installed.then_some(Action::Remove),
            Tab::Updates => {
                let repo = self.available.get(&pkg.name)?;
                (pkg.installed && compare(&repo.version, &pkg.version).is_gt())
                    .then_some(Action::Upgrade)
            }
        }
    }
}

// This is the view's numeric comparison, not the manager's solver.
// Missing runs are zero. A single < or > is inclusive in this UI.
fn compare(a: &str, b: &str) -> Ordering {
    fn runs(x: &str) -> impl Iterator<Item = f64> + '_ {
        x.split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().unwrap_or(0.))
    }
    let (mut left, mut right) = (runs(a), runs(b));
    loop {
        let (x, y) = (left.next(), right.next());
        if (x, y) == (None, None) {
            return Ordering::Equal;
        }
        let ord = x.unwrap_or_default().total_cmp(&y.unwrap_or_default());
        if !ord.is_eq() {
            return ord;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Dependency<'a> {
    pub name: &'a str,
    pub op: &'a str,
    pub version: &'a str,
}
impl<'a> Dependency<'a> {
    pub fn parse(raw: &'a str) -> Self {
        let raw = raw.trim();
        let op = |c| matches!(c, '>' | '<' | '=' | '~');
        let i = raw
            .find(|c: char| c.is_whitespace() || op(c))
            .unwrap_or(raw.len());
        let rest = raw[i..].trim_start().trim_start_matches('(').trim_start();
        let j = rest.find(|c| !op(c)).unwrap_or(rest.len());
        Self {
            name: &raw[..i],
            op: &rest[..j],
            version: rest[j..].trim_end_matches(')').trim(),
        }
    }
    pub fn satisfied(&self, v: &str) -> bool {
        let c = compare(v, self.version);
        match self.op {
            "" => true,
            "<" | "<=" => !c.is_gt(),
            ">" | ">=" => !c.is_lt(),
            "<<" => c.is_lt(),
            ">>" => c.is_gt(),
            "=" => c.is_eq(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dependency_and_updates_are_not_apk_version_order() {
        for (a, b, c) in [
            ("10.0", "9.99", Ordering::Greater),
            ("1.2~rc3", "1.2-r3", Ordering::Equal),
            ("v1.2.0", "1.2", Ordering::Equal),
            ("1.4-r02", "1.4-r3", Ordering::Less),
        ] {
            assert_eq!(compare(a, b), c);
        }
        for op in ["<", "<=", ">", ">=", "=", "<<", ">>", "~"] {
            let s = format!("liba ({op} 1.0)");
            let d = Dependency::parse(&s);
            assert_eq!((d.name, d.op, d.version), ("liba", op, "1.0"));
            assert_eq!(d.satisfied("1"), !matches!(op, "<<" | ">>" | "~"));
        }
    }
    #[test]
    fn opkg_continuations_and_raw_versus_numeric_versions() {
        let installed=Index::parse("Package: item\nStatus: install user installed\nVersion: 1.2.0\nDescription: alpha\n more\nProvides: other, any\n\nPackage: luci-i18n-base-de\n\n").unwrap();
        let available=Index::parse("Package: item\nVersion: 1.2\n\nPackage: luci-i18n-addon-de\n\nPackage: luci-i18n-addon-fr\n\n").unwrap();
        let db = Database::new(available, installed);
        assert_eq!(
            db.installed.providers("other").next().unwrap().description,
            "alpha\nmore"
        );
        assert_eq!(
            db.action(Tab::Available, db.available.get("item").unwrap()),
            Some(Action::Upgrade)
        );
        assert_eq!(
            db.action(Tab::Updates, db.installed.get("item").unwrap()),
            None
        );
        assert_eq!(db.suggestions("luci-app-addon"), ["luci-i18n-addon-de"]);
        assert!(!db.visible("luci-i18n-addon-fr", Filter::Language));
        assert!(db.visible("luci-i18n-base-fr", Filter::Language));
    }
}
