//! Runtime APK alternative selection. This code never executes a link target.
use rustix::fs::{self, AtFlags, Dir, Mode, OFlags, ResolveFlags};
use rustix::io::Errno;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) const ACTION: &str = "--apk-alternatives";
const DATABASE: &str = "lib/apk/packages";
const DEFAULT_SOURCE: &str = "/bin/busybox";
const MAX_MANIFEST: u64 = 64 * 1024;

#[derive(Clone, Copy)]
enum Change {
    Install,
    Remove,
}

#[derive(Debug, PartialEq, Eq)]
struct Alternative<'a> {
    priority: i64,
    target: &'a str,
    source: &'a str,
}

fn image_path(path: &str) -> io::Result<&Path> {
    let path = Path::new(path);
    let rel = path.strip_prefix("/").map_err(io::Error::other)?;
    if rel.as_os_str().is_empty()
        || rel
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
        || path.as_os_str().as_encoded_bytes().contains(&0)
    {
        return Err(io::Error::other("expected an absolute alternatives path"));
    }
    Ok(rel)
}

fn parse(content: &str) -> io::Result<Vec<Alternative<'_>>> {
    content
        .split_ascii_whitespace()
        .map(|record| {
            let mut fields = record.split(':');
            let (Some(priority), Some(target), Some(source), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                return Err(io::Error::other("invalid APK alternatives record"));
            };
            image_path(target)?;
            image_path(source)?;
            let priority = priority.parse().map_err(io::Error::other)?;
            Ok(Alternative {
                priority,
                target,
                source,
            })
        })
        .collect()
}

fn directory(root: &File, path: impl AsRef<Path>) -> io::Result<File> {
    Ok(fs::openat2(
        root,
        path.as_ref(),
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
    )?
    .into())
}

fn manifest(database: &File, name: &str) -> io::Result<String> {
    let file: File = fs::openat(
        database,
        name,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )?
    .into();
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("APK alternatives must be a regular file"));
    }
    let mut content = String::new();
    file.take(MAX_MANIFEST + 1).read_to_string(&mut content)?;
    if content.len() as u64 > MAX_MANIFEST {
        return Err(io::Error::other("APK alternatives manifest too large"));
    }
    Ok(content)
}

fn destination<'a>(
    change: Change,
    candidate: &Alternative<'a>,
    rows: &'a [Alternative<'a>],
) -> Option<&'a str> {
    let mut best = (0, DEFAULT_SOURCE);
    for other in rows {
        if other.target == candidate.target
            && other.source != candidate.source
            && other.priority > best.0
        {
            best = (other.priority, other.source);
        }
    }
    (best.0 < candidate.priority).then_some(match change {
        Change::Install => candidate.source,
        Change::Remove => best.1,
    })
}

fn replace(root: &File, target: &str, source: &str) -> io::Result<()> {
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let target = image_path(target)?;
    let parent = target
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = target
        .file_name()
        .ok_or_else(|| io::Error::other("missing alternative name"))?;
    let dir = directory(root, parent)?;
    for _ in 0..64 {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let tmp = format!(".owrt-alt-{}-{serial}", std::process::id());
        match fs::symlinkat(source, &dir, tmp.as_str()) {
            Ok(()) => (),
            Err(Errno::EXIST) => continue,
            Err(error) => return Err(error.into()),
        }
        let result = fs::renameat(&dir, tmp.as_str(), &dir, name);
        if result.is_err() {
            let _ = fs::unlinkat(&dir, tmp.as_str(), AtFlags::empty());
        }
        return result.map_err(Into::into);
    }
    Err(io::Error::other("cannot allocate an alternative link name"))
}

fn apply(
    root: &File,
    change: Change,
    package: &str,
    mut written: impl Write,
    mut errors: impl Write,
) -> io::Result<u8> {
    if package.is_empty()
        || matches!(package, "." | "..")
        || !package
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
    {
        return Err(io::Error::other("invalid APK name for alternatives"));
    }
    let database = match directory(root, DATABASE) {
        Ok(db) => db,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let selected = format!("{package}.alternatives");
    let own = match manifest(&database, &selected) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let candidates = parse(&own)?;
    if candidates.is_empty() {
        return Ok(0);
    }
    let mut names = Vec::new();
    for entry in Dir::read_from(&database)? {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if !name.starts_with(b".") && name.ends_with(b".alternatives") {
            names.push(
                std::str::from_utf8(name)
                    .map_err(io::Error::other)?
                    .to_owned(),
            );
        }
    }
    names.sort_unstable();
    let mut sources = Vec::with_capacity(names.len());
    for name in names {
        sources.push(if name == selected {
            own.clone()
        } else {
            manifest(&database, &name)?
        });
    }
    let rows = sources
        .iter()
        .map(|source| parse(source))
        .collect::<io::Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let mut failed = false;
    for alternative in &candidates {
        if let Some(source) = destination(change, alternative, &rows) {
            match replace(root, alternative.target, source) {
                Ok(()) => writeln!(
                    written,
                    "add alternative: {} -> {source}",
                    alternative.target
                )?,
                Err(error) => {
                    failed = true;
                    writeln!(errors, "APK alternative {}: {error}", alternative.target)?;
                }
            }
        }
    }
    Ok(u8::from(failed))
}

pub(super) fn run(args: impl Iterator<Item = std::ffi::OsString>) -> io::Result<u8> {
    if std::env::var_os("IPKG_INSTROOT").is_some_and(|root| !root.is_empty()) {
        return Err(io::Error::other(
            "target alternatives applet cannot update an offline root",
        ));
    }
    let mut args = args.into_iter();
    let (Some(action), Some(package), None) = (args.next(), args.next(), args.next()) else {
        return Err(io::Error::other("expected APK alternatives ACTION PACKAGE"));
    };
    let change = match action.to_str() {
        Some("install") => Change::Install,
        Some("remove") => Change::Remove,
        // The sourced legacy helper quietly ignores other actions.
        _ => return Ok(0),
    };
    let package = package
        .to_str()
        .ok_or_else(|| io::Error::other("invalid APK name"))?;
    apply(
        &File::open("/")?,
        change,
        package,
        io::stdout().lock(),
        io::stderr().lock(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs as stdfs, path::PathBuf};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let template = std::env::temp_dir().join("owrt-alternatives-XXXXXX");
            let (file, path) = owrt_uci::sys::mkstemp(template.to_str().unwrap()).unwrap();
            drop(file);
            stdfs::remove_file(&path).unwrap();
            let root = Self(path.into());
            for dir in [DATABASE, "usr/bin", "sbin", "bin"] {
                stdfs::create_dir_all(root.0.join(dir)).unwrap();
            }
            root
        }
        fn manifest(&self, name: &str, data: &str) {
            stdfs::write(
                self.0.join(DATABASE).join(format!("{name}.alternatives")),
                data,
            )
            .unwrap();
        }
        fn apply(&self, change: Change, package: &str) -> io::Result<(u8, String, String)> {
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = apply(&File::open(&self.0)?, change, package, &mut out, &mut err)?;
            Ok((
                code,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            ))
        }
        fn target(&self, name: &str) -> io::Result<PathBuf> {
            stdfs::read_link(self.0.join(image_path(name)?))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = stdfs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn original_ordered_priorities_and_default_on_removal() {
        let f = Fixture::new();
        const TARGET: &str = "/usr/bin/tool";
        for (own, competitors, change, expected) in [
            (100, &[][..], Change::Install, Some("/bin/prova")),
            (100, &[("b", 100, "/bin/provb")], Change::Install, None),
            (100, &[("b", 200, "/bin/provb")], Change::Install, None),
            (
                200,
                &[("b", 100, "/bin/provb")],
                Change::Install,
                Some("/bin/prova"),
            ),
            (100, &[("b", 100, "/bin/provb")], Change::Remove, None),
            (
                300,
                &[("b", 100, "/bin/provb"), ("c", 200, "/bin/provc")],
                Change::Remove,
                Some("/bin/provc"),
            ),
            (
                300,
                &[("b", 100, "/bin/provb"), ("c", 100, "/bin/provc")],
                Change::Remove,
                Some("/bin/provb"),
            ),
            (100, &[("b", 200, "/bin/provb")], Change::Remove, None),
            (100, &[], Change::Remove, Some("/bin/busybox")),
            (
                100,
                &[("b", 900, "/bin/prova"), ("c", 50, "/bin/provc")],
                Change::Remove,
                Some("/bin/provc"),
            ),
            (0, &[], Change::Install, None),
        ] {
            for id in ["b", "c"] {
                let _ = stdfs::remove_file(f.0.join(DATABASE).join(format!("{id}.alternatives")));
            }
            let candidate = f.0.join("usr/bin/tool");
            let _ = stdfs::remove_file(&candidate);
            std::os::unix::fs::symlink("/bin/previous", &candidate).unwrap();
            f.manifest("a", &format!("{own}:{TARGET}:/bin/prova"));
            // Reverse write order to prove lexicographic manifest tie-break, not readdir order.
            for (id, priority, source) in competitors.iter().rev() {
                f.manifest(id, &format!("{priority}:{TARGET}:{source}"));
            }
            let (code, out, err) = f.apply(change, "a").unwrap();
            assert_eq!(code, 0);
            assert!(err.is_empty());
            assert_eq!(
                out,
                expected.map_or_else(String::new, |source| format!(
                    "add alternative: {TARGET} -> {source}\n"
                ))
            );
            assert_eq!(
                f.target(TARGET).unwrap(),
                Path::new(expected.unwrap_or("/bin/previous"))
            );
        }
    }

    #[test]
    fn four_pinned_manifests_install_and_restore_all_reference_links() {
        let f = Fixture::new();
        // Both frozen images ship these four identical manifests.
        let manifests = [
            (
                "dropbear",
                "100:/usr/bin/ssh-keygen:/usr/sbin/dropbear 100:/usr/bin/scp:/usr/sbin/dropbear 100:/usr/bin/ssh:/usr/sbin/dropbear",
            ),
            ("logd", "200:/sbin/logread:/usr/libexec/logread-ubox"),
            (
                "ubox",
                "100:/sbin/rmmod:/sbin/kmodloader 100:/sbin/insmod:/sbin/kmodloader 100:/sbin/lsmod:/sbin/kmodloader 100:/sbin/modinfo:/sbin/kmodloader 100:/sbin/modprobe:/sbin/kmodloader",
            ),
            ("uclient-fetch", "200:/usr/bin/wget:/bin/uclient-fetch"),
        ];
        for (name, data) in manifests {
            f.manifest(name, data);
        }
        for change in [Change::Install, Change::Remove] {
            for (name, data) in manifests {
                let (code, out, err) = f.apply(change, name).unwrap();
                assert_eq!(code, 0);
                assert!(err.is_empty());
                let records = parse(data).unwrap();
                assert_eq!(out.lines().count(), records.len());
                for row in records {
                    let source = match change {
                        Change::Install => row.source,
                        Change::Remove => DEFAULT_SOURCE,
                    };
                    assert_eq!(f.target(row.target).unwrap(), Path::new(source));
                }
            }
        }
    }

    #[test]
    fn unrelated_missing_path_cannot_skip_competitors_for_later_targets() {
        let f = Fixture::new();
        f.manifest(
            "a",
            "100:/usr/bin/tool:/bin/prova 100:/sbin/second:/bin/prova",
        );
        f.manifest(
            "b",
            "200:/usr/bin/tool:/bin/provb 200:/sbin/second:/bin/provb",
        );
        f.manifest("z", "10:/bin/irrelevant:/bin/provc");
        assert_eq!(
            f.apply(Change::Install, "a").unwrap(),
            (0, String::new(), String::new())
        );
        assert!(f.target("/usr/bin/tool").is_err() && f.target("/sbin/second").is_err());
    }

    #[test]
    fn errors_report_only_link_failures_and_never_report_success_for_them() {
        let f = Fixture::new();
        assert_eq!(
            f.apply(Change::Install, "missing").unwrap(),
            (0, String::new(), String::new())
        );
        f.manifest(
            "a",
            "100:/missing/route:/bin/prova 100:/usr/bin/tool:/bin/prova",
        );
        let (code, out, err) = f.apply(Change::Install, "a").unwrap();
        assert_eq!(code, 1);
        assert!(err.contains("/missing/route"));
        assert_eq!(out, "add alternative: /usr/bin/tool -> /bin/prova\n");
        assert_eq!(f.target("/usr/bin/tool").unwrap(), Path::new("/bin/prova"));
        f.manifest("a", "100:/usr/bin/tool:/bin/provb invalid-manifest-line");
        assert!(f.apply(Change::Install, "a").is_err());
        assert_eq!(f.target("/usr/bin/tool").unwrap(), Path::new("/bin/prova"));
    }
}
