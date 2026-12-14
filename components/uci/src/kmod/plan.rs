//! Stable admission and execution. Dependencies are resolved once, when
//! a file enters a plan. The active set never contains aliases. Each
//! numbered manifest line is a barrier; deferred names share a final pass.
use super::catalog::{dependencies, weight, Catalog, FileModule, Id, Phase, State};
use super::{insert, Log};
use std::io::{self, ErrorKind};

/// A dependency without a target must remain unsatisfied, including
/// after every other pending item has loaded successfully.
enum Need {
    Known(Id),
    Missing,
}

struct Request {
    id: Id,
    needs: Vec<Need>,
}

fn sort_requests(catalog: &Catalog, requests: &mut [Request]) {
    requests.sort_unstable_by(|a, b| {
        catalog.items[a.id.0]
            .name
            .iter()
            .map(weight)
            .cmp(catalog.items[b.id.0].name.iter().map(weight))
    });
}

/// Discovery order is not diagnostic order. Walk only the new requests,
/// starting at canonical root names and descending at each declared edge.
/// Mark a request *before* descent: a shared subtree reports each of its
/// missing edges once and a cycle cannot recurse. This pass only runs on error.
#[cold]
fn report_missing(
    catalog: &Catalog,
    root_count: usize,
    added: &mut [Request],
    mut report: impl FnMut(&[u8]),
) {
    // The discovery queue admits all explicit roots before any child.
    // Reuse the execution comparator without sorting a second data type.
    let (roots, rest) = added.split_at_mut(root_count);
    sort_requests(catalog, roots);
    let mut unseen = vec![None; catalog.items.len()];
    for request in roots.iter().chain(rest.iter()) {
        unseen[request.id.0] = Some(request);
    }
    let mut enter = |id: Id| {
        let request = unseen[id.0].take()?;
        let State::File(file) = &catalog.items[id.0].state else {
            return None;
        };
        Some(dependencies(&file.deps).zip(&request.needs))
    };
    let mut path = Vec::new();
    for root in roots.iter() {
        path.extend(enter(root.id));
        while let Some(frame) = path.last_mut() {
            match frame.next() {
                Some((name, Need::Missing)) => report(name),
                Some((_, Need::Known(child))) => path.extend(enter(*child)),
                None => {
                    path.pop();
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Plan {
    active: Vec<Request>,
    roots: Vec<Id>,
    seen_round: bool,
    edges: usize,
}

impl Plan {
    /// An explicit blacklist governs direct requests. A required dependency
    /// is handled separately, just as in the pinned loader.
    pub(super) fn select(&mut self, catalog: &mut Catalog, id: Id, args: Option<&[u8]>) {
        let State::File(file) = &mut catalog.items[id.0].state else {
            return;
        };
        if file.phase == Phase::Blacklisted {
            return;
        }
        if let Some(extra) = args {
            match &mut file.options {
                Some(opts) => {
                    opts.push(b' ');
                    opts.extend_from_slice(extra);
                }
                None => file.options = Some(extra.to_vec()),
            }
        }
        if file.phase == Phase::Available {
            file.phase = Phase::Pending;
            self.roots.push(id);
        }
    }

    fn expand(&mut self, catalog: &mut Catalog, log: &Log) -> io::Result<()> {
        if self.roots.is_empty() {
            return Ok(());
        }
        // Preserve the explicit root prefix for diagnostics. Mark on
        // discovery: even a cycle or diamond enqueues each file at most once.
        let root_count = self.roots.len();
        let start = self.active.len();
        let mut missing = false;
        let mut next = 0;
        while let Some(&id) = self.roots.get(next) {
            next += 1;
            let State::File(file) = &catalog.items[id.0].state else {
                return Err(ErrorKind::InvalidData.into());
            };
            let mut needs = Vec::new();
            for dep in dependencies(&file.deps) {
                if self.edges >= 16_384 {
                    return Err(ErrorKind::FileTooLarge.into());
                }
                self.edges += 1;
                if let Some(target) = catalog.lookup(dep) {
                    needs.push(Need::Known(target));
                } else {
                    missing = true;
                    needs.push(Need::Missing);
                }
            }
            for dep in &needs {
                let Need::Known(target) = dep else { continue };
                if let State::File(child) = &mut catalog.items[target.0].state {
                    if matches!(child.phase, Phase::Available | Phase::Blacklisted) {
                        child.phase = Phase::Pending;
                        self.roots.push(*target);
                    }
                }
            }
            self.active.push(Request { id, needs });
        }
        if missing {
            report_missing(catalog, root_count, &mut self.active[start..], |dep| {
                log.error(&[b"failed to find dependency ", dep])
            });
        }
        self.roots.clear();
        sort_requests(catalog, &mut self.active);
        Ok(())
    }

    /// Keep the reference's wave order: a later name may observe an earlier
    /// success in the same round. A failure is not retried on each numbered
    /// line. There is at most one no-progress retry before termination.
    pub(super) fn apply(
        &mut self,
        catalog: &mut Catalog,
        log: &Log,
        final_pass: bool,
    ) -> io::Result<()> {
        self.execute(catalog, log, final_pass, |file| {
            insert(
                &file.path,
                Some(file.snapshot),
                file.options.as_deref().unwrap_or_default(),
                log,
            )
            .is_ok()
        })
    }

    fn execute(
        &mut self,
        catalog: &mut Catalog,
        log: &Log,
        final_pass: bool,
        mut load: impl FnMut(&FileModule) -> bool,
    ) -> io::Result<()> {
        self.expand(catalog, log)?;
        let mut retry = false;
        loop {
            let count = self.active.len();
            let mut failed = 0;
            self.active.retain(|request| {
                let ready = request.needs.iter().all(|dep|
                    matches!(dep, Need::Known(id) if !matches!(catalog.items[id.0].state, State::File(_))));
                let entry = &mut catalog.items[request.id.0];
                let State::File(file) = &mut entry.state else { return false };
                if ready && (file.phase != Phase::Failed || retry) {
                    if load(file) {
                        entry.state = State::Loaded;
                        return false;
                    }
                    file.phase = Phase::Failed;
                }
                failed += usize::from(file.phase == Phase::Failed);
                true
            });
            let progress = count != self.active.len();
            let retry_next = final_pass
                && failed != 0
                && if progress {
                    failed == self.active.len()
                } else {
                    !retry && self.seen_round
                };
            self.seen_round = true;
            if !progress && !retry_next {
                return Ok(());
            }
            retry = retry_next;
        }
    }

    pub(super) fn report(&self, catalog: &Catalog, log: &Log, loader: bool) -> bool {
        let count = self.active.len();
        if count == 0 {
            return true;
        }
        let plural: &[u8] = if count == 1 { b"" } else { b"s" };
        log.error(&[
            count.to_string().as_bytes(),
            b" module",
            plural,
            b" could not be probed",
        ]);
        for request in &self.active {
            let item = &catalog.items[request.id.0];
            if !loader {
                log.error(&[b"- ", &item.name]);
                continue;
            }
            let mut failed = 0;
            let State::File(file) = &item.state else {
                continue;
            };
            for (name, dep) in dependencies(&file.deps).zip(&request.needs) {
                match dep {
                    Need::Missing => log.error(&[b"missing dependency ", name]),
                    Need::Known(id) if matches!(catalog.items[id.0].state, State::File(_)) => {
                        log.error(&[b"dependency not loaded ", name]);
                    }
                    _ => continue,
                }
                failed += 1;
            }
            log.error(&[b"- ", &item.name, b" - ", failed.to_string().as_bytes()]);
        }
        false
    }
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
