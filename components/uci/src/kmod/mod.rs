//! Optional Linux module manager for the existing multicall image.
//! Separate invocations share neither a registry nor any process state.
//! Only insmod and the planner hand original image bytes to the kernel.
#![forbid(unsafe_code)]

mod catalog;
mod elf;
mod files;
mod plan;
mod system;

use catalog::{name, Catalog, Phase, State};
use plan::Plan;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

// Separate ceilings for temporary tables, the entire retained metadata
// index, configuration, and a single kernel image (see decision 0042).
const LIMIT: usize = 1 << 20;
const MAX_IMAGE: usize = 16 << 20;

#[derive(Default)]
struct Budget(usize);

impl Budget {
    fn take(&mut self, amount: usize) -> io::Result<()> {
        self.0 = self
            .0
            .checked_add(amount)
            .filter(|sum| *sum <= LIMIT)
            .ok_or(ErrorKind::FileTooLarge)?;
        Ok(())
    }
}

// Catch normal package replacements and concurrent truncation without
// pinning one file descriptor per catalog entry. This is not a signature:
// only the kernel authenticates module contents.
#[derive(Clone, Copy, Eq, PartialEq)]
#[cfg_attr(test, derive(Default))]
struct Snapshot {
    device: u64,
    inode: u64,
    changed: (i64, i64),
    size: usize,
}

impl Snapshot {
    fn new(file: &File) -> io::Result<Self> {
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
            size: metadata.len() as usize,
        })
    }

    fn verify(self, file: &File) -> io::Result<()> {
        if Self::new(file)? != self {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

fn regular(path: &Path) -> io::Result<(File, Snapshot)> {
    // Don't wait indefinitely on a FIFO where a manifest or module is expected.
    let f = File::options()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(path)?;
    let snapshot = Snapshot::new(&f)?;
    Ok((f, snapshot))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Applet {
    Insmod,
    Rmmod,
    Lsmod,
    Modinfo,
    Probe,
    Loader,
}

impl Applet {
    fn from_path(path: &[u8]) -> Option<Self> {
        Some(match path.rsplit(|c| *c == b'/').next()? {
            b"insmod" => Self::Insmod,
            b"rmmod" => Self::Rmmod,
            b"lsmod" => Self::Lsmod,
            b"modinfo" => Self::Modinfo,
            b"modprobe" => Self::Probe,
            b"kmodloader" => Self::Loader,
            _ => return None,
        })
    }

    fn ident(self) -> &'static CStr {
        match self {
            Self::Insmod => c"insmod",
            Self::Rmmod => c"rmmod",
            Self::Lsmod => c"lsmod",
            Self::Modinfo => c"modinfo",
            Self::Probe => c"modprobe",
            Self::Loader => c"kmodloader",
        }
    }
}

struct Log {
    applet: Applet,
    verbose: bool,
}

impl Log {
    fn emit(&self, priority: u8, parts: &[&[u8]]) {
        let mut line = parts.concat();
        line.push(b'\n');
        system::emit(self, priority, &line);
    }

    fn error(&self, parts: &[&[u8]]) {
        self.emit(3, parts);
    }
    fn warn(&self, parts: &[&[u8]]) {
        self.emit(4, parts);
    }
    fn info(&self, parts: &[&[u8]]) {
        if self.verbose {
            self.emit(6, parts);
        }
    }

    fn usage(&self) -> io::Result<()> {
        match self.applet {
            Applet::Insmod => self.info(&[b"Usage:\n\tinsmod filename [args]"]),
            Applet::Probe => self.info(&[b"Usage:\n\tmodprobe [-q] [-v] filename\n\tmodprobe -a [-q] [-v] filename [filename...]"]),
            _ => self.info(&[b"Usage:\n\t", self.applet.ident().to_bytes(), b" module"]),
        }
        Err(ErrorKind::InvalidInput.into())
    }
}

fn image(path: &Path, expected: Option<Snapshot>, log: &Log) -> io::Result<Vec<u8>> {
    let path_bytes = path.as_os_str().as_bytes();
    let (mut file, snapshot) = regular(path).inspect_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            log.error(&[b"missing module ", path_bytes]);
        } else {
            log.error(&[b"cannot open ", path_bytes]);
        }
    })?;
    if expected.is_some_and(|prior| prior != snapshot) {
        log.error(&[b"module changed since discovery: ", path_bytes]);
        return Err(ErrorKind::InvalidData.into());
    }
    let size = snapshot.size;
    if size > MAX_IMAGE {
        return Err(ErrorKind::FileTooLarge.into());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| ErrorKind::OutOfMemory)?;
    bytes.resize(size, 0);
    file.read_exact(&mut bytes)
        .and_then(|_| snapshot.verify(&file))
        .inspect_err(|_| log.error(&[b"failed to read full module ", path_bytes]))?;
    Ok(bytes)
}

fn insert(path: &Path, expected: Option<Snapshot>, params: &[u8], log: &Log) -> io::Result<()> {
    let bytes = image(path, expected, log)?;
    let opts = CString::new(params)?;
    match system::insert(&bytes, &opts) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}

fn insmod(args: &[&[u8]], log: &Log) -> io::Result<()> {
    let Some((arg, rest)) = args.split_first() else {
        return log.usage();
    };
    let raw = name(arg);
    if catalog::loaded(log)?.iter().any(|entry| {
        entry
            .name
            .iter()
            .map(catalog::weight)
            .eq(raw.iter().map(catalog::weight))
    }) {
        log.error(&[b"module is already loaded - ", raw]);
        return Err(ErrorKind::AlreadyExists.into());
    }
    let dirs = files::directories(log).inspect_err(|_| {
        let _ = io::stderr().write_all(b"Failed to find the folder holding the modules\n");
    })?;
    let Some(path) = files::resolve(&dirs, arg).or_else(|| files::resolve(&dirs, raw)) else {
        io::stderr().write_all(
            &[
                b"Failed to find ",
                raw,
                b". Maybe it is a built in module ?\n",
            ]
            .concat(),
        )?;
        return Err(ErrorKind::NotFound.into());
    };
    let start = rest
        .iter()
        .position(|a| !a.is_empty())
        .unwrap_or(rest.len());
    insert(&path, None, &rest[start..].join(&b' '), log).inspect_err(|_| {
        let found = files::resolve(&dirs, raw);
        log.error(&[
            b"failed to insert ",
            found
                .as_ref()
                .map_or(&b"(null)"[..], |p| p.as_os_str().as_bytes()),
        ]);
    })
}

fn rmmod(arg: &[u8], log: &Log) -> io::Result<()> {
    let mut catalog = Catalog::default();
    catalog.loaded(log)?;
    catalog.builtins(&files::directories(log)?, log)?;
    let Some(id) = catalog.lookup(name(arg)) else {
        log.error(&[b"module is not loaded"]);
        return Err(ErrorKind::NotFound.into());
    };
    let module = &catalog.items[id.0];
    if !matches!(module.state, State::Loaded) {
        log.error(&[b"module is builtin"]);
        return Err(ErrorKind::InvalidInput.into());
    }
    system::remove(&CString::new(&*module.name)?)
        .inspect_err(|_| log.error(&[b"unloading the module failed"]))
}

fn scan(log: &Log, builtin: bool) -> io::Result<Catalog> {
    let mut config = files::config()?;
    let dirs = files::directories(log)?;
    let mut catalog = Catalog::default();
    catalog.files(&dirs, &mut config, log)?;
    catalog.loaded(log)?;
    if builtin {
        catalog.builtins(&dirs, log)?;
    }
    Ok(catalog)
}

fn probe(mut args: &[&[u8]], program: &[u8], log: &mut Log) -> io::Result<()> {
    let (mut all, mut verbose, mut quiet) = (false, false, false);
    while let Some((option, rest)) = args.split_first() {
        if !option.starts_with(b"-") || option.len() == 1 {
            break;
        }
        args = rest;
        if *option == b"--" {
            break;
        }
        for &flag in &option[1..] {
            match flag {
                b'a' => all = true,
                b'q' => quiet = true,
                b'v' => verbose = true,
                _ => {
                    io::stderr().write_all(
                        &[program, b": unrecognized option: ", &[flag, b'\n']].concat(),
                    )?;
                    return log.usage();
                }
            }
        }
    }
    if args.is_empty() {
        return log.usage();
    }
    log.verbose = verbose;
    let mut catalog = scan(log, true)?;
    let mut plan = Plan::default();
    let mut missing = false;
    for arg in if all { args } else { &args[..1] } {
        let raw = name(arg);
        let Some(id) = catalog.lookup(raw) else {
            if !quiet {
                log.error(&[b"failed to find a module named ", raw]);
            }
            missing = true;
            continue;
        };
        let reason: &[u8] = match &catalog.items[id.0].state {
            State::Loaded => b" is already loaded",
            State::Builtin => b" is builtin",
            State::File(f) if f.phase == Phase::Blacklisted => b" is blacklisted",
            State::File(_) => {
                plan.select(&mut catalog, id, None);
                continue;
            }
        };
        if !quiet {
            log.info(&[raw, reason]);
        }
    }
    plan.apply(&mut catalog, log, true)?;
    if !plan.report(&catalog, log, false) || missing {
        return Err(ErrorKind::NotFound.into());
    }
    Ok(())
}

fn loader(prefix: &[u8], log: &Log) -> io::Result<()> {
    let mut catalog = scan(log, false)?;
    let mut plan = Plan::default();
    let pattern = [prefix, b"*"].concat();
    log.info(&[b"loading kernel modules from ", &pattern]);
    let mut budget = Budget::default();
    for file in files::manifests(&pattern)? {
        // ubox compares (basename[0] - '0') <= 9 without a lower bound.
        let immediate = file
            .file_name()
            .and_then(|s| s.as_bytes().first())
            .is_some_and(|b| *b <= b'9');
        let data = match files::read(&file, LIMIT) {
            Ok(data) => data,
            Err(e) => {
                log.error(&[b"failed to open ", file.as_os_str().as_bytes()]);
                if e.kind() == ErrorKind::FileTooLarge {
                    return Err(e);
                }
                continue;
            }
        };
        budget.take(data.len())?;
        for line in data.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
            if line.contains(&0) {
                return Err(ErrorKind::InvalidData.into());
            }
            let mut fields = line.splitn(2, |b| *b == b' ');
            let Some(id) = catalog.lookup(name(fields.next().unwrap_or_default())) else {
                continue;
            };
            if !matches!(&catalog.items[id.0].state, State::File(f) if f.phase != Phase::Blacklisted)
            {
                continue;
            }
            plan.select(&mut catalog, id, fields.next());
            if immediate {
                plan.apply(&mut catalog, log, false)?;
            }
        }
    }
    plan.apply(&mut catalog, log, true)?;
    if plan.report(&catalog, log, true) {
        log.info(&[b"done loading kernel modules from ", &pattern]);
    }
    // Historical boot contract: report insertion failures in kmsg, but
    // return success after a successful scan. modprobe has different status.
    Ok(())
}

fn run(log: &mut Log, program: &[u8], args: &[&[u8]]) -> io::Result<()> {
    match log.applet {
        Applet::Insmod => insmod(args, log),
        Applet::Rmmod => match args {
            [arg] => rmmod(arg, log),
            _ => log.usage(),
        },
        Applet::Probe => probe(args, program, log),
        Applet::Loader => loader(args.first().copied().unwrap_or(system::DEFAULT), log),
        Applet::Lsmod | Applet::Modinfo => {
            let mut out = io::BufWriter::with_capacity(1024, io::stdout().lock());
            if log.applet == Applet::Lsmod {
                catalog::list(log, &mut out)?;
            } else {
                let [target] = args else { return log.usage() };
                let dirs = files::directories(log)?;
                let mut catalog = Catalog::for_info(name(target));
                catalog.files(&dirs, &mut files::Options::new(), log)?;
                catalog.builtins(&dirs, log)?;
                catalog.describe(target, &mut out, log)?;
            }
            out.flush()
        }
    }
}

/// Is this basename one of the six opt-in module entry points?
pub fn is_applet(path: &[u8]) -> bool {
    Applet::from_path(path).is_some()
}

/// Run a module applet, including argv[0]. Returns the process exit code.
/// Uses the caller's existing permissions; never elevates or forces a load.
pub fn command(argv: &[&[u8]]) -> i32 {
    let Some((program, args)) = argv.split_first() else {
        return 255;
    };
    let Some(applet) = Applet::from_path(program) else {
        return 255;
    };
    let mut log = Log {
        applet,
        verbose: true,
    };
    match run(&mut log, program, args) {
        Ok(()) => 0,
        Err(e) => {
            if e.kind() == ErrorKind::FileTooLarge {
                log.error(&[b"module resource limit exceeded"]);
            }
            if e.kind() == ErrorKind::OutOfMemory {
                log.error(&[b"out of memory"]);
            }
            255
        }
    }
}
