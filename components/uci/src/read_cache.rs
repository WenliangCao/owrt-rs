//! Bounded reuse of a base file's parse, validated by rereading all its bytes.
//! Paths, access decisions, file locks and delta files are never cached.

use crate::context::{Context, FLAG_STRICT};
use crate::model::{OptionValue, Package};
use crate::{parse, Result};

const INPUT_LIMIT: usize = 32 * 1024;
const ENTRY_LIMIT: usize = 128 * 1024;
const TOTAL_LIMIT: usize = 256 * 1024;
const MAX_ENTRIES: usize = 8;
const MAX_SPARES: usize = 4;

struct Entry {
    bytes: Vec<u8>,
    flags: u32,
    name: String,
    package: Option<Package>,
    retained_bytes: usize,
}

/// Bounded LRU reuse of strict base-file parses, validated by rereading all bytes.
///
/// For owned loads (`file::load_cached`), a parse is retained after two reads of
/// identical bytes for the same package name/flags, avoiding model copies on cold
/// one-shot files while still hitting across alternating packages (up to 8 entries).
/// For read-only visitors (`file::visit_cached`), a fresh parse is retained directly
/// and lent by `&Package` with zero cloning.
/// Total retained input/model/spare capacity stays within 256 KiB (each entry within
/// 128 KiB) and scratch within 32 KiB. Allocator bookkeeping is additional.
#[derive(Default)]
pub struct ReadCache {
    entries: Vec<Entry>,
    scratch: Vec<u8>,
    spares: Vec<(Package, usize)>,
    total_bytes: usize,
}

impl std::fmt::Debug for ReadCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadCache")
            .field("entries", &self.entries.len())
            .field("scratch_capacity", &self.scratch.capacity())
            .field("spares", &self.spares.len())
            .field("total_bytes", &self.total_bytes)
            .finish_non_exhaustive()
    }
}

fn model_bytes(p: &Package) -> usize {
    let mut bytes = std::mem::size_of::<Package>()
        + p.name.capacity()
        + p.sections.capacity() * std::mem::size_of::<crate::Section>();
    for s in &p.sections {
        bytes += s.name.capacity()
            + s.ty.capacity()
            + s.options.capacity() * std::mem::size_of::<crate::Opt>();
        for o in &s.options {
            bytes += o.name.capacity();
            match &o.value {
                OptionValue::Str(s) => bytes += if s.len() > 15 { s.len() } else { 0 },
                OptionValue::List(items) => {
                    bytes += items.capacity() * std::mem::size_of::<crate::model::Bytes>();
                    bytes += items
                        .iter()
                        .filter(|s| s.len() > 15)
                        .map(|s| s.len())
                        .sum::<usize>();
                }
            }
        }
    }
    bytes
}

// A recycled result may contain another session's deltas. Overwrite every
// model field from the validated base before any current delta is replayed.
fn reuse_model(target: &mut Package, source: &Package) {
    target.name.clone_from(&source.name);
    target.has_delta = source.has_delta;
    target.uses_conf2 = source.uses_conf2;
    target.path.clone_from(&source.path);
    target.n_section = source.n_section;
    target.delta.clone_from(&source.delta);
    target.saved_delta.clone_from(&source.saved_delta);
    target
        .sections
        .resize_with(source.sections.len(), || crate::Section {
            name: String::new(),
            ty: String::new(),
            anonymous: false,
            options: Vec::new(),
        });
    for (dst, src) in target.sections.iter_mut().zip(&source.sections) {
        dst.name.clone_from(&src.name);
        dst.ty.clone_from(&src.ty);
        dst.anonymous = src.anonymous;
        dst.options.resize_with(src.options.len(), || crate::Opt {
            name: String::new(),
            value: OptionValue::Str(Default::default()),
        });
        for (dst, src) in dst.options.iter_mut().zip(&src.options) {
            dst.name.clone_from(&src.name);
            match (&mut dst.value, &src.value) {
                (OptionValue::Str(dst), OptionValue::Str(src)) => dst.clone_from(src),
                (OptionValue::List(dst), OptionValue::List(src)) => dst.clone_from(src),
                _ => dst.value = src.value.clone(),
            }
        }
    }
}

impl ReadCache {
    fn evict_to_fit(&mut self, incoming: usize) {
        while self.total_bytes + incoming > TOTAL_LIMIT {
            if let Some((_, bytes)) = self.spares.pop() {
                self.total_bytes -= bytes;
            } else if let Some(entry) = self.entries.pop() {
                self.total_bytes -= entry.retained_bytes;
            } else {
                break;
            }
        }
        while self.entries.len() >= MAX_ENTRIES {
            if let Some(entry) = self.entries.pop() {
                self.total_bytes -= entry.retained_bytes;
            }
        }
    }

    fn find_entry(&self, name: &str, flags: u32) -> Option<usize> {
        self.entries
            .iter()
            .position(|e| e.flags == flags && e.name == name)
    }

    fn remove_name(&mut self, name: &str) {
        let mut i = 0;
        while i < self.entries.len() {
            if self.entries[i].name == name {
                let removed = self.entries.remove(i);
                self.total_bytes -= removed.retained_bytes;
            } else {
                i += 1;
            }
        }
        let mut i = 0;
        while i < self.spares.len() {
            if self.spares[i].0.name == name {
                let (_, bytes) = self.spares.remove(i);
                self.total_bytes -= bytes;
            } else {
                i += 1;
            }
        }
    }

    fn take_spare(&mut self, name: &str) -> Option<Package> {
        let idx = self
            .spares
            .iter()
            .position(|(p, _)| p.name == name)
            .or_else(|| (!self.spares.is_empty()).then_some(0))?;
        let (pkg, bytes) = self.spares.remove(idx);
        self.total_bytes -= bytes;
        Some(pkg)
    }

    /// Return an owned result for allocation reuse on the next identical base
    /// read. Its contents are never authoritative: every field is overwritten
    /// before the next caller's current delta chain is applied.
    pub fn recycle(&mut self, mut package: Package) {
        let Some(entry) = self
            .entries
            .iter()
            .find(|e| e.name == package.name && e.package.is_some())
        else {
            return;
        };
        package.path = None;
        package.delta = Vec::new();
        package.saved_delta = Vec::new();
        let pkg_bytes = model_bytes(&package);
        if entry.retained_bytes + pkg_bytes > ENTRY_LIMIT {
            return;
        }
        // Replace an existing spare for the same package name if present.
        if let Some(pos) = self.spares.iter().position(|(p, _)| p.name == package.name) {
            let (_, old_bytes) = self.spares.remove(pos);
            self.total_bytes -= old_bytes;
        }
        while self.spares.len() >= MAX_SPARES {
            if let Some((_, old_bytes)) = self.spares.pop() {
                self.total_bytes -= old_bytes;
            }
        }
        if self.total_bytes + pkg_bytes > TOTAL_LIMIT {
            while self.total_bytes + pkg_bytes > TOTAL_LIMIT {
                if let Some((_, old_bytes)) = self.spares.pop() {
                    self.total_bytes -= old_bytes;
                } else {
                    return;
                }
            }
        }
        self.total_bytes += pkg_bytes;
        self.spares.insert(0, (package, pkg_bytes));
    }

    pub(crate) fn take_buffer(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.scratch)
    }

    fn retain_buffer(&mut self, input: Vec<u8>) {
        self.scratch = if input.capacity() <= INPUT_LIMIT {
            input
        } else {
            Vec::new()
        };
    }

    fn touch_mru(&mut self, idx: usize) {
        if idx > 0 {
            let entry = self.entries.remove(idx);
            self.entries.insert(0, entry);
        }
    }

    // `file::load_impl` has already read through EOF under the file lock.
    // Move that buffer instead of copying its bytes into a second read buffer.
    pub(crate) fn import(
        &mut self,
        ctx: &mut Context,
        input: Vec<u8>,
        name: &str,
    ) -> Result<Option<usize>> {
        // Non-strict parsing may succeed after emitting errors. Preserve all
        // those side effects, and existing-package/duplicate handling too.
        if !ctx.root.is_empty() || ctx.flags & FLAG_STRICT == 0 {
            let result = parse::import(ctx, &mut input.as_slice(), Some(name), None, true);
            self.retain_buffer(input);
            return result;
        }
        let found = self.find_entry(name, ctx.flags);
        let repeated = found.is_some_and(|i| self.entries[i].bytes == input);
        if repeated {
            let idx = found.unwrap();
            if self.entries[idx].package.is_some() {
                self.touch_mru(idx);
                ctx.cleanup();
                let spare = self.take_spare(name);
                let cached = self.entries[0].package.as_ref().unwrap();
                let package = match spare {
                    Some(mut spare) => {
                        reuse_model(&mut spare, cached);
                        spare
                    }
                    None => cached.clone(),
                };
                ctx.root.push(package);
                self.retain_buffer(input);
                return Ok(Some(0));
            }
        }
        let result = parse::import(ctx, &mut input.as_slice(), Some(name), None, true);
        // Only an unambiguous successful base parse can become an entry.
        let success = input.len() <= INPUT_LIMIT
            && result == Ok(Some(0))
            && ctx.err.is_none()
            && input.capacity() + name.len() <= ENTRY_LIMIT;
        if let Some(idx) = found {
            let old = self.entries.remove(idx);
            self.total_bytes -= old.retained_bytes;
            if !success {
                self.remove_name(name);
                self.retain_buffer(input);
                return result;
            }
            let old_buf = old.bytes;
            let package = (repeated
                && model_bytes(&ctx.root[0]) + input.capacity() + name.len() <= ENTRY_LIMIT)
                .then(|| ctx.root[0].clone());
            let name_owned = name.to_owned();
            let retained_bytes =
                input.capacity() + name_owned.capacity() + package.as_ref().map_or(0, model_bytes);
            if retained_bytes <= ENTRY_LIMIT {
                self.evict_to_fit(retained_bytes);
                self.total_bytes += retained_bytes;
                self.entries.insert(
                    0,
                    Entry {
                        bytes: input,
                        flags: ctx.flags,
                        name: name_owned,
                        package,
                        retained_bytes,
                    },
                );
                self.retain_buffer(old_buf);
            } else {
                self.retain_buffer(input);
            }
        } else if success {
            let name_owned = name.to_owned();
            let retained_bytes = input.capacity() + name_owned.capacity();
            if retained_bytes <= ENTRY_LIMIT {
                self.evict_to_fit(retained_bytes);
                self.total_bytes += retained_bytes;
                self.entries.insert(
                    0,
                    Entry {
                        bytes: input,
                        flags: ctx.flags,
                        name: name_owned,
                        package: None,
                        retained_bytes,
                    },
                );
            } else {
                self.retain_buffer(input);
            }
        } else {
            self.remove_name(name);
            self.retain_buffer(input);
        }
        result
    }

    /// Zero-clone read-only import: validates all bytes against the LRU cache and
    /// lends `&Package` directly to `f` without cloning the model.
    pub(crate) fn visit_import<R>(
        &mut self,
        ctx: &mut Context,
        input: Vec<u8>,
        name: &str,
        f: impl FnOnce(&Package) -> R,
    ) -> Result<Option<R>> {
        if !ctx.root.is_empty() || ctx.flags & FLAG_STRICT == 0 {
            let res = parse::import(ctx, &mut input.as_slice(), Some(name), None, true);
            self.retain_buffer(input);
            return match res? {
                Some(pidx) => {
                    let out = f(&ctx.root[pidx]);
                    ctx.root.remove(pidx);
                    Ok(Some(out))
                }
                None => Ok(None),
            };
        }
        if let Some(idx) = self.find_entry(name, ctx.flags) {
            if self.entries[idx].bytes == input && self.entries[idx].package.is_some() {
                self.touch_mru(idx);
                ctx.cleanup();
                self.retain_buffer(input);
                let out = f(self.entries[0].package.as_ref().unwrap());
                return Ok(Some(out));
            }
            let old = self.entries.remove(idx);
            self.total_bytes -= old.retained_bytes;
        }
        let res = parse::import(ctx, &mut input.as_slice(), Some(name), None, true);
        let Some(pidx) = res? else {
            self.remove_name(name);
            self.retain_buffer(input);
            return Ok(None);
        };
        let pkg = ctx.root.remove(pidx);
        let out = f(&pkg);
        let name_owned = name.to_owned();
        let pkg_bytes = model_bytes(&pkg);
        let retained_bytes = input.capacity() + name_owned.capacity() + pkg_bytes;
        if input.len() <= INPUT_LIMIT && ctx.err.is_none() && retained_bytes <= ENTRY_LIMIT {
            self.evict_to_fit(retained_bytes);
            self.total_bytes += retained_bytes;
            self.entries.insert(
                0,
                Entry {
                    bytes: input,
                    flags: ctx.flags,
                    name: name_owned,
                    package: Some(pkg),
                    retained_bytes,
                },
            );
        } else {
            self.retain_buffer(input);
        }
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{ParseInfo, FLAG_PERROR};
    use crate::Error;
    use std::io::Cursor;

    type Observation = (
        Result<Option<usize>>,
        Vec<Package>,
        Option<Error>,
        Option<ParseInfo>,
    );

    fn observe(cache: Option<&mut ReadCache>, input: &[u8], name: &str, flags: u32) -> Observation {
        let mut ctx = Context::new();
        ctx.flags = flags & !FLAG_PERROR;
        let result = match cache {
            Some(cache) => cache.import(&mut ctx, input.to_vec(), name),
            None => parse::import(&mut ctx, &mut Cursor::new(input), Some(name), None, true),
        };
        (result, ctx.root, ctx.err, ctx.pctx)
    }

    #[test]
    fn cached_parse_matches_live_bytes_names_flags_and_errors() {
        let mut cache = ReadCache::default();
        let mut cases: Vec<Vec<u8>> = vec![
            b"config example 'a'\noption value 'first'\nlist x one\nlist x two\n".to_vec(),
            b"config example 'a'\noption value 'other'\nlist x one\nlist x two\n".to_vec(),
            b"config example\noption value 'raw\xff'\n".to_vec(),
            b"config example a\noption value 'unterminated".to_vec(),
            b"config example a\ninvalid command\noption value after\n".to_vec(),
            b"config example a\noption value before\0 discarded\noption next yes\n".to_vec(),
            b"config example a\noption a one\\\n two\n".to_vec(),
            Vec::new(),
        ];
        cases.push(
            format!(
                "config example a\noption big '{}'\n",
                "v".repeat(INPUT_LIMIT + 1)
            )
            .into_bytes(),
        );
        for flags in [FLAG_STRICT, 0, FLAG_STRICT] {
            for name in ["one", "two", "bad/name"] {
                for input in &cases {
                    let expected = observe(None, input, name, flags);
                    for _ in 0..3 {
                        let actual = observe(Some(&mut cache), input, name, flags);
                        assert_eq!(
                            actual,
                            expected,
                            "name={name} flags={flags} len={}",
                            input.len()
                        );
                    }
                    assert!(cache.scratch.capacity() <= INPUT_LIMIT);
                    let mut counted = 0usize;
                    for entry in &cache.entries {
                        let e_bytes = entry.bytes.capacity()
                            + entry.name.capacity()
                            + entry.package.as_ref().map_or(0, model_bytes);
                        assert!(e_bytes <= ENTRY_LIMIT);
                        assert_eq!(e_bytes, entry.retained_bytes);
                        counted += e_bytes;
                    }
                    for (spare, bytes) in &cache.spares {
                        assert_eq!(model_bytes(spare), *bytes);
                        counted += *bytes;
                    }
                    assert_eq!(counted, cache.total_bytes);
                    assert!(cache.total_bytes <= TOTAL_LIMIT);
                }
            }
        }
    }

    #[test]
    fn caller_mutation_cannot_change_cached_base() {
        let bytes = b"config example a\noption value first\n";
        let mut cache = ReadCache::default();
        let expected = observe(None, bytes, "one", FLAG_STRICT);
        let mut first = observe(Some(&mut cache), bytes, "one", FLAG_STRICT);
        first.1[0].sections.clear();
        assert_eq!(
            observe(Some(&mut cache), bytes, "one", FLAG_STRICT),
            expected
        );
        assert!(cache.entries[0].package.is_some());
        assert_eq!(
            observe(Some(&mut cache), bytes, "one", FLAG_STRICT),
            expected
        );
    }

    #[test]
    fn recycled_models_are_bounded_and_overwritten_after_arbitrary_mutation() {
        let bytes =
            b"config example a\noption value 'long base scalar value'\nlist x one\nlist x two\n";
        let mut cache = ReadCache::default();
        for _ in 0..3 {
            observe(Some(&mut cache), bytes, "one", FLAG_STRICT)
                .0
                .unwrap();
        }
        let expected = observe(None, bytes, "one", FLAG_STRICT);
        let mut working = expected.1[0].clone();
        working.name = "another".to_owned();
        working.sections[0].options[0].value = OptionValue::List(vec!["different".into()]);
        working.sections[0].options[1].value = OptionValue::Str("different".into());
        working.n_section = 100;
        working.has_delta = true;
        working.uses_conf2 = true;
        working.path = Some("other/path".to_owned());
        // Recycle under matching package name; mutate everything else.
        working.name = "one".to_owned();
        cache.recycle(working);
        assert!(!cache.spares.is_empty());
        assert_eq!(
            observe(Some(&mut cache), bytes, "one", FLAG_STRICT),
            expected
        );
        let mut oversized = expected.1[0].clone();
        oversized.sections.reserve(ENTRY_LIMIT);
        cache.recycle(oversized);
        assert!(cache.spares.is_empty());
        cache.recycle(expected.1[0].clone());
        assert!(!cache.spares.is_empty());
        assert!(
            observe(Some(&mut cache), b"invalid command\n", "one", FLAG_STRICT)
                .0
                .is_err()
        );
        assert!(cache.entries.is_empty());
        assert!(cache.spares.is_empty());
    }

    #[test]
    fn model_capacity_limit_rejects_many_small_sections() {
        let bytes = "config x\n".repeat(2500).into_bytes();
        assert!(bytes.len() < INPUT_LIMIT);
        let mut cache = ReadCache::default();
        let expected = observe(None, &bytes, "one", FLAG_STRICT);
        assert_eq!(
            observe(Some(&mut cache), &bytes, "one", FLAG_STRICT),
            expected
        );
        assert_eq!(
            observe(Some(&mut cache), &bytes, "one", FLAG_STRICT),
            expected
        );
        assert!(cache.entries[0].package.is_none());
    }

    #[test]
    fn alternating_packages_both_cache_and_recycle() {
        let a = b"config example a\noption v first\n";
        let b = b"config example b\noption v second\n";
        let mut cache = ReadCache::default();
        for _ in 0..3 {
            let mut ra = observe(Some(&mut cache), a, "pkg_a", FLAG_STRICT);
            assert!(ra.0.is_ok());
            cache.recycle(ra.1.pop().unwrap());
            let mut rb = observe(Some(&mut cache), b, "pkg_b", FLAG_STRICT);
            assert!(rb.0.is_ok());
            cache.recycle(rb.1.pop().unwrap());
        }
        assert_eq!(cache.entries.len(), 2);
        assert!(cache.entries.iter().all(|e| e.package.is_some()));
        assert_eq!(cache.spares.len(), 2);
    }
}
