//! One invocation's namespace. Match alias leaders in first-seen order,
//! but keep every match for modinfo. Never conflate a lookup spelling with
//! a path, or a path with the canonical argument for delete_module.
use super::{elf, files, system, Budget, Log, Snapshot, LIMIT};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// MODULE_NAME_LEN includes the terminator on both supported LP64 targets.
const NAME_MAX: usize = 55;
const MAX_NAMES: usize = 16_384;
const MAX_MODULES: usize = 4096;

pub(super) fn name(path: &[u8]) -> &[u8] {
    let base = path
        .rsplit(|c| *c == b'/')
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    let short = &base[..base.len().min(NAME_MAX)];
    &short[..short
        .windows(3)
        .position(|w| w == b".ko")
        .unwrap_or(short.len())]
}

pub(super) fn weight(c: &u8) -> u8 {
    if *c == b'_' {
        b'-'
    } else {
        *c
    }
}

fn key(raw: &[u8]) -> Cow<'_, [u8]> {
    if raw.contains(&b'_') {
        Cow::Owned(raw.iter().map(weight).collect())
    } else {
        Cow::Borrowed(raw)
    }
}

pub(super) fn dependencies(values: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut list = values.split(|c| *c == b',').take_while(|d| !d.is_empty());
    let first = list.next();
    first
        .into_iter()
        .chain(list)
        .take_while(move |_| first != Some(b"-"))
}

// A missing/ambiguous dependency list must not authorize an insertion.
// Listing metadata is still useful for diagnosing such an image.
fn valid_dependencies(list: &[u8]) -> bool {
    list.is_empty()
        || list == b"-"
        || list.split(|b| *b == b',').all(|name| {
            !name.is_empty()
                && name.len() <= NAME_MAX
                && name != b"-"
                && !name.iter().any(|b| *b == b'/' || b.is_ascii_whitespace())
        })
}

fn fields(bytes: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    bytes
        .split(|&v| v == 0)
        .filter(|s| !s.is_empty())
        .map_while(|line| {
            let split = line.iter().position(|v| *v == b'=')?;
            Some((&line[..split], &line[split + 1..]))
        })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Id(pub(super) usize);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Available,
    Blacklisted,
    Pending,
    Failed,
}

pub(super) enum State {
    Builtin,
    Loaded,
    // Keep the 251 built-in entries compact. A measured trade: one
    // extra allocation for each actual file, no path-sized enum for
    // everything else (see the layout counterfactual).
    File(Box<FileModule>),
}

pub(super) struct FileModule {
    pub(super) path: PathBuf,
    pub(super) snapshot: Snapshot,
    pub(super) options: Option<Vec<u8>>,
    pub(super) deps: Box<[u8]>,
    pub(super) phase: Phase,
}

pub(super) struct Module {
    pub(super) name: Box<[u8]>,
    pub(super) state: State,
}

#[derive(Default)]
pub(super) struct Catalog {
    pub(super) items: Vec<Module>,
    index: BTreeMap<Box<[u8]>, Id>,
    // Store display data only for a requested modinfo key. No second open
    // and no duplicate metadata retained on a boot or probe path.
    query: Option<Vec<u8>>,
    hits: Vec<(Id, Box<[u8]>, usize)>,
    memberships: usize,
    bytes: Budget,
}

fn index_name(index: &mut BTreeMap<Box<[u8]>, Id>, raw: &[u8], id: Id) {
    index
        .entry(key(raw).into_owned().into_boxed_slice())
        .or_insert(id);
}

impl Catalog {
    pub(super) fn for_info(target: &[u8]) -> Self {
        Self {
            query: Some(key(target).into_owned()),
            ..Self::default()
        }
    }

    pub(super) fn lookup(&self, raw: &[u8]) -> Option<Id> {
        // The usual Linux name fits on the stack. Avoid allocating just
        // to look up an underscored dependency or a /proc/modules entry.
        if raw.len() <= NAME_MAX && raw.contains(&b'_') {
            let mut short = [0; NAME_MAX];
            for (dst, src) in short.iter_mut().zip(raw) {
                *dst = weight(src);
            }
            return self.index.get(&short[..raw.len()]).copied();
        }
        self.index.get(key(raw).as_ref()).copied()
    }

    pub(super) fn register(
        &mut self,
        name: Box<[u8]>,
        state: State,
        data: &[u8],
    ) -> io::Result<()> {
        let raw = name.as_ref();
        self.bytes.take(raw.len() + data.len())?;
        let id = Id(self.items.len());
        if id.0 >= MAX_MODULES || self.memberships >= MAX_NAMES {
            return Err(ErrorKind::FileTooLarge.into());
        }
        let mut state = state;
        let mut declared = false;
        let is_alias = |tag: &[u8], value: &[u8]| {
            tag == b"alias" && !raw.iter().map(weight).eq(value.iter().map(weight))
        };
        // Finish validating the record and admitting all aliases before
        // exposing its ID. Never leave a partial, dangling index on error.
        let mut memberships = self.memberships + 1;
        for (tag, value) in fields(data) {
            if tag == b"depends" {
                if let State::File(file) = &mut state {
                    if self.query.is_none() && (declared || !valid_dependencies(value)) {
                        return Err(ErrorKind::InvalidData.into());
                    }
                    file.deps = value.into();
                    declared = true;
                }
            }
            memberships += usize::from(is_alias(tag, value));
        }
        if matches!(state, State::File(_)) && self.query.is_none() && !declared {
            return Err(ErrorKind::InvalidData.into());
        }
        if memberships > MAX_NAMES {
            return Err(ErrorKind::FileTooLarge.into());
        }
        let matches = |s: &[u8]| {
            self.query
                .as_deref()
                .is_some_and(|q| s.iter().map(weight).eq(q.iter().copied()))
        };
        let mut count = usize::from(matches(raw));
        index_name(&mut self.index, raw, id);
        if memberships > self.memberships + 1 {
            for (tag, value) in fields(data) {
                if is_alias(tag, value) {
                    index_name(&mut self.index, value, id);
                    count += usize::from(matches(value));
                }
            }
        }
        self.memberships = memberships;
        if count > 0 {
            self.hits.push((id, data.into(), count));
        }
        self.items.push(Module { name, state });
        Ok(())
    }

    pub(super) fn files(
        &mut self,
        dirs: &[PathBuf],
        options: &mut files::Options,
        log: &Log,
    ) -> io::Result<()> {
        let mut reader = elf::Reader::default();
        let mut failed = false;
        let mut paths = Budget::default();
        for dir in dirs {
            for path in files::modules(dir)? {
                paths.take(path.as_os_str().len())?;
                let raw = name(path.as_os_str().as_bytes());
                if self.lookup(raw).is_some() {
                    continue;
                }
                let (snapshot, data) = match reader.read(&path) {
                    Ok(data) => data,
                    Err(_) => {
                        log.error(&[
                            b"failed to load the .modinfo section from ",
                            path.as_os_str().as_bytes(),
                        ]);
                        failed = true;
                        continue;
                    }
                };
                let (phase, params) = match options.remove(raw) {
                    Some(files::Setting::Blacklist) => (Phase::Blacklisted, None),
                    Some(files::Setting::Options(value)) => (Phase::Available, Some(value)),
                    None => (Phase::Available, None),
                };
                let module_name: Box<[u8]> = raw.into();
                let file = FileModule {
                    path,
                    snapshot,
                    phase,
                    options: params,
                    deps: Box::default(),
                };
                self.register(module_name, State::File(Box::new(file)), data)
                    .inspect_err(|_| log.error(&[b"invalid module catalog entry"]))?;
            }
        }
        if failed {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    pub(super) fn builtins(&mut self, dirs: &[PathBuf], log: &Log) -> io::Result<()> {
        let locate = |file: &str| dirs.iter().map(|dir| dir.join(file)).find(|p| p.is_file());
        let Some(list) = locate("modules.builtin") else {
            return Ok(());
        };
        let names = files::read(&list, LIMIT)?;
        if names.is_empty() {
            return Ok(());
        }
        let mut meta = None;
        for row in names.split_inclusive(|c| *c == b'\n') {
            let raw = name(row);
            if self
                .lookup(raw)
                .is_some_and(|id| self.items[id.0].name.as_ref() == raw)
            {
                log.warn(&[b"found duplicate builtin module ", raw]);
                continue;
            }
            if meta.is_none() {
                let builtins = locate("modules.builtin.modinfo")
                    .ok_or_else(|| {
                        log.error(&[b"cannot find modinfo path of module - ", raw]);
                        ErrorKind::NotFound.into()
                    })
                    .and_then(|path| files::read(&path, LIMIT))
                    .and_then(|data| builtin_index(data, self.query.is_some()));
                if builtins.is_err() {
                    log.error(&[b"failed to find info for builtin module ", raw]);
                }
                meta = Some(builtins?);
            }
            let data = meta
                .as_ref()
                .and_then(|m| m.get(raw))
                .map_or(&[][..], Vec::as_slice);
            self.register(raw.into(), State::Builtin, data)?;
        }
        Ok(())
    }

    pub(super) fn loaded(&mut self, log: &Log) -> io::Result<()> {
        for entry in loaded(log)? {
            if let Some(id) = self.lookup(&entry.name) {
                self.items[id.0].state = State::Loaded;
            } else {
                self.register(entry.name, State::Loaded, b"")?;
            }
        }
        Ok(())
    }

    pub(super) fn describe(&self, target: &[u8], out: &mut dyn Write, log: &Log) -> io::Result<()> {
        if self.hits.is_empty() {
            log.error(&[b"cannot find module - ", target]);
            return Err(ErrorKind::NotFound.into());
        }
        let mut output_budget = 8 * LIMIT;
        for (id, info, count) in &self.hits {
            output_budget = output_budget
                .checked_sub((info.len() + 1) * count)
                .ok_or(ErrorKind::FileTooLarge)?;
            for _ in 0..*count {
                let item = &self.items[id.0];
                match &item.state {
                    State::File(file) => {
                        out.write_all(b"filename:\t")?;
                        out.write_all(file.path.as_os_str().as_bytes())?;
                        out.write_all(b"\n")?;
                    }
                    State::Builtin => {
                        out.write_all(b"name:\t\t")?;
                        out.write_all(&item.name)?;
                        out.write_all(b"\nfilename:\t(builtin)\n")?;
                    }
                    State::Loaded => return Err(ErrorKind::InvalidData.into()),
                }
                describe_fields(out, info)?;
            }
        }
        Ok(())
    }
}

type Builtins = BTreeMap<Box<[u8]>, Vec<u8>>;

fn builtin_index(data: Vec<u8>, describe: bool) -> io::Result<Builtins> {
    if data.last() != Some(&0) {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut result = BTreeMap::new();
    for field in data.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let Some(prefix) = field.iter().position(|b| *b == b'.') else {
            break;
        };
        let module = &field[..prefix];
        let value = &field[prefix + 1..];
        // Non-query invocations only need aliases. Preserve a malformed
        // key as the per-module terminator used by the upstream iterator.
        if !describe && !value.starts_with(b"alias=") && value.contains(&b'=') {
            continue;
        }
        let entry = if let Some(entry) = result.get_mut(module) {
            entry
        } else {
            if result.len() >= MAX_MODULES {
                return Err(ErrorKind::FileTooLarge.into());
            }
            result
                .entry(Box::<[u8]>::from(module))
                .or_insert_with(Vec::new)
        };
        entry.extend_from_slice(value);
        entry.push(0);
    }
    Ok(result)
}

#[derive(Default)]
struct Param<'a> {
    description: Option<&'a [u8]>,
    kind: Option<&'a [u8]>,
}

fn describe_fields(out: &mut dyn Write, data: &[u8]) -> io::Result<()> {
    let mut params = BTreeMap::<&[u8], Param<'_>>::new();
    let mut order = Vec::new();
    for (tag, value) in fields(data) {
        if !tag.starts_with(b"parm") {
            out.write_all(tag)?;
            out.write_all(if tag.len() < 7 { b":\t\t" } else { b":\t" })?;
            out.write_all(value)?;
            out.write_all(b"\n")?;
        } else {
            let Some(sep) = value.iter().position(|b| *b == b':') else {
                break;
            };
            let name = &value[..sep];
            if order.len() >= MAX_NAMES {
                return Err(ErrorKind::FileTooLarge.into());
            }
            let param = params.entry(name).or_insert_with(|| {
                order.push(name);
                Param::default()
            });
            let text = Some(&value[sep + 1..]);
            if tag == b"parmtype" {
                param.kind = text;
            } else {
                param.description = text;
            }
        }
    }
    for name in order.into_iter().rev() {
        let param = &params[name];
        out.write_all(b"parm:\t\t")?;
        out.write_all(name)?;
        if let Some(desc) = param.description {
            out.write_all(b":")?;
            out.write_all(desc)?;
        }
        if let Some(kind) = param.kind {
            out.write_all(b" (")?;
            out.write_all(kind)?;
            out.write_all(b")")?;
        }
        out.write_all(b"\n")?;
    }
    Ok(())
}

pub(super) struct Loaded {
    pub(super) name: Box<[u8]>,
    size: i32,
    usage: i32,
    users: Box<[u8]>,
}

fn decimal(s: &[u8]) -> i32 {
    std::str::from_utf8(s)
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or(0)
}

pub(super) fn loaded(log: &Log) -> io::Result<Vec<Loaded>> {
    let data = files::read(Path::new(system::PROC), LIMIT).inspect_err(|_| {
        log.error(&[b"failed to open /proc/modules"]);
    })?;
    let mut entries = Vec::new();
    for row in data.split(|&b| b == b'\n') {
        let mut words = row.split(|&b| b == b' ').filter(|s| !s.is_empty());
        let (Some(name), Some(size), Some(usage), Some(users)) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            continue;
        };
        if entries.len() >= MAX_MODULES {
            return Err(ErrorKind::FileTooLarge.into());
        }
        entries.push(Loaded {
            name: name.into(),
            size: decimal(size),
            usage: decimal(usage),
            users: users.into(),
        });
    }
    Ok(entries)
}

pub(super) fn list(log: &Log, out: &mut dyn Write) -> io::Result<()> {
    let mut entries = loaded(log)?;
    entries.sort_by(|a, b| a.name.iter().map(weight).cmp(b.name.iter().map(weight)));
    for entry in entries {
        out.write_all(&entry.name)?;
        out.write_all(&b"                    "[entry.name.len().min(20)..])?;
        write!(out, "{:8}{:3} ", entry.size, entry.usage)?;
        for (i, dep) in dependencies(&entry.users).enumerate() {
            if i != 0 {
                out.write_all(b",")?;
            }
            out.write_all(dep)?;
        }
        out.write_all(b"\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_identifiers_and_order_are_distinct_from_file_spelling() {
        assert_eq!(name(b"/x/aa-\xff.ko.xz"), b"aa-\xff");
        assert_eq!(name(&[b'q'; 80]).len(), 55);
        assert_eq!(key(b"ppp_generic"), key(b"ppp-generic"));
        assert_ne!(key(b"ppp_generic"), key(b"ppp-Generic"));
        assert!(key(b"a_b") < key(b"a0"));
        assert_ne!(key(b"device:*"), key(b"device:1"));
    }

    #[test]
    fn empty_edges_are_not_silently_dropped() {
        for bad in [
            b"foo,,bar".as_slice(),
            b"a,",
            b",a",
            b"a,-,b",
            b"../name",
            b"x y",
            &[b'a'; 56],
        ] {
            assert!(!valid_dependencies(bad));
        }
        for good in [b"".as_slice(), b"-", b"a_b,c-d", &[b'q'; 55]] {
            assert!(valid_dependencies(good));
        }
    }
}
