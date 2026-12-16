//! Candidate for the release's one-shot logging defaults, independent of the logger.
use owrt_uci::{Context, OptionValue, Ptr, file, ops, sys};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

pub(super) const ACTION: &str = "--log-settings-default";
const MARKER: &str = "/etc/owrt-log-settings-v1";

fn changes(value: Option<&OptionValue>, legacy: &[u8]) -> bool {
    let value = match value {
        None => return true,
        Some(OptionValue::Str(value)) => value.as_slice(),
        Some(OptionValue::List(items)) => match items.as_slice() {
            [] => return true,
            [value] => value.as_slice(),
            _ => return false,
        },
    };
    // A shell command substitution strips trailing line feeds from uci get.
    let last = value.iter().rposition(|byte| *byte != b'\n');
    let value = &value[..last.map_or(0, |index| index + 1)];
    value.is_empty() || value == legacy
}

fn configure(ctx: &mut Context<'_>) -> io::Result<PathBuf> {
    let err = |error| io::Error::other(format!("log settings: {error}"));
    let mut section = Ptr::default();
    ops::lookup_ptr(ctx, &mut section, Some(b"system.@system[0]"), true).map_err(err)?;
    let (Some(package), Some(_)) = (section.p, section.s) else {
        return Err(io::Error::other("missing system section for log settings"));
    };
    for (key, old, new) in [
        (
            b"system.@system[0].log_size".as_slice(),
            b"128".as_slice(),
            b"2048".as_slice(),
        ),
        (b"system.@system[0].conloglevel", b"8", b"4"),
    ] {
        let mut ptr = Ptr::default();
        ops::lookup_ptr(ctx, &mut ptr, Some(key), true).map_err(err)?;
        let (Some(p), Some(s)) = (ptr.p, ptr.s) else {
            return Err(io::Error::other("system section disappeared"));
        };
        let value = ptr
            .o
            .map(|index| &ctx.root[p].sections[s].options[index].value);
        if changes(value, old) {
            ptr.value = Some(new.to_vec());
            ops::set(ctx, &mut ptr, false).map_err(err)?;
        }
    }
    let path = ctx.root[package]
        .path
        .as_ref()
        .ok_or_else(|| io::Error::other("missing system package path"))?;
    let path = fs::canonicalize(path)?;
    // The original also commits pending system edits when both settings are custom.
    file::commit(ctx, package, false).map_err(err)?;
    Ok(path)
}

fn parent(path: &Path) -> io::Result<&Path> {
    path.parent()
        .ok_or_else(|| io::Error::other("missing log settings directory"))
}

fn publish(marker: &Path) -> io::Result<()> {
    let dir = parent(marker)?;
    let template = dir.join(".owrt-log-settings-XXXXXX");
    let template = template
        .to_str()
        .ok_or_else(|| io::Error::other("invalid log settings directory"))?;
    let (mut staged, name) = sys::mkstemp(template)?;
    let result = (|| {
        staged.write_all(b"complete\n")?;
        staged.sync_all()?;
        match renameat_with(CWD, name.as_str(), CWD, marker, RenameFlags::NOREPLACE) {
            Ok(()) => File::open(dir)?.sync_all(),
            Err(Errno::EXIST) if marker.try_exists()? => Ok(()),
            Err(error) => Err(error.into()),
        }
    })();
    // Only the staged temporary path is ours to remove; never roll back a
    // published marker after a directory sync error.
    let _ = fs::remove_file(name);
    result
}

fn complete(
    marker: &Path,
    commit: impl FnOnce() -> io::Result<PathBuf>,
    sync_config: impl FnOnce(&Path) -> io::Result<()>,
    publish_marker: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<u8> {
    if !marker.try_exists()? {
        let path = commit()?;
        sync_config(&path)?;
        publish_marker(marker)?;
    }
    Ok(0)
}

pub(super) fn run() -> io::Result<u8> {
    complete(
        Path::new(MARKER),
        || configure(&mut Context::new()),
        |path| {
            File::open(path)?.sync_all()?;
            File::open(parent(path)?)?.sync_all()
        },
        publish,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_uci::delta;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let base = std::env::temp_dir();
            let template = base.join("owrt-log-default-XXXXXX");
            let (placeholder, path) = sys::mkstemp(template.to_str().unwrap()).unwrap();
            drop(placeholder);
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
            let fixture = Self(path.into());
            fs::create_dir(fixture.0.join("config")).unwrap();
            fs::create_dir(fixture.0.join("pending")).unwrap();
            fixture
        }

        fn context(&self) -> Context<'static> {
            let mut context = Context::new();
            context.set_confdir(self.0.join("config").to_str().unwrap());
            context.set_conf2dir("");
            context.delta_path.clear();
            delta::set_savedir(&mut context, self.0.join("pending").to_str().unwrap());
            context
        }

        fn config(&self) -> PathBuf {
            self.0.join("config/system")
        }

        fn marker(&self) -> PathBuf {
            self.0.join("owrt-log-settings-v1")
        }

        fn migrate(&self) -> io::Result<u8> {
            complete(
                &self.marker(),
                || configure(&mut self.context()),
                |path| File::open(parent(path)?)?.sync_all(),
                publish,
            )
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn old_defaults_and_empty_values_only_change_first_system_section() {
        for (old_size, old_level, expected_size, expected_level) in [
            ("", "", "2048", "4"),
            ("128", "8", "2048", "4"),
            ("256", "6", "256", "6"),
            ("128", "6", "2048", "6"),
        ] {
            let f = Fixture::new();
            fs::write(f.config(), format!(
                "config system 'first'\n option log_size '{old_size}'\n option conloglevel '{old_level}'\nconfig system 'second'\n option log_size '128'\n option conloglevel '8'\n"
            )).unwrap();
            assert_eq!(f.migrate().unwrap(), 0);
            let config = fs::read_to_string(f.config()).unwrap();
            let (first, second) = config.split_once("config system 'second'").unwrap();
            assert!(first.contains(&format!("option log_size '{expected_size}'")));
            assert!(first.contains(&format!("option conloglevel '{expected_level}'")));
            assert!(
                second.contains("option log_size '128'")
                    && second.contains("option conloglevel '8'")
            );
            assert_eq!(fs::read(f.marker()).unwrap(), b"complete\n");
        }
        let missing = Fixture::new();
        fs::write(missing.config(), "config note ignored\n").unwrap();
        assert!(missing.migrate().is_err());
        assert!(!missing.marker().exists());
    }

    #[test]
    fn failures_leave_marker_pending_until_publish_and_never_repeat_after_it() {
        let f = Fixture::new();
        fs::write(f.config(), "config system first\n").unwrap();
        let marker = f.marker();
        assert!(
            complete(
                &marker,
                || configure(&mut f.context()),
                |_| Err(io::Error::other("inert sync error")),
                |_| panic!("publication after failed config sync")
            )
            .is_err()
        );
        assert!(!marker.exists());
        let config = fs::read_to_string(f.config()).unwrap();
        assert!(config.contains("option log_size '2048'"));
        assert!(config.contains("option conloglevel '4'"));

        assert!(
            complete(
                &marker,
                || configure(&mut f.context()),
                |_| Ok(()),
                |_| Err(io::Error::other("inert publish error"))
            )
            .is_err()
        );
        assert!(!marker.exists());
        assert!(
            complete(
                &marker,
                || configure(&mut f.context()),
                |_| Ok(()),
                |marker| {
                    publish(marker)?;
                    Err(io::Error::other("inert directory sync error after rename"))
                }
            )
            .is_err()
        );
        assert_eq!(fs::read(&marker).unwrap(), b"complete\n");

        fs::write(&marker, b"custom").unwrap();
        assert_eq!(
            complete(
                &marker,
                || panic!("existing marker should stop all work"),
                |_| panic!("unexpected config sync"),
                |_| panic!("unexpected marker publish")
            )
            .unwrap(),
            0
        );
        assert_eq!(fs::read(&marker).unwrap(), b"custom");
        publish(&marker).unwrap();
        assert_eq!(fs::read(&marker).unwrap(), b"custom");
    }

    #[test]
    fn commits_an_existing_pending_system_change_even_for_custom_defaults() {
        let f = Fixture::new();
        fs::write(
            f.config(),
            "config system custom\n option log_size '256'\n option conloglevel '6'\n",
        )
        .unwrap();
        let mut ctx = f.context();
        let mut ptr = Ptr::default();
        ops::lookup_ptr(
            &mut ctx,
            &mut ptr,
            Some(b"system.custom.note=synthetic"),
            true,
        )
        .unwrap();
        ops::set(&mut ctx, &mut ptr, false).unwrap();
        delta::save(&mut ctx, ptr.p.unwrap()).unwrap();
        assert_eq!(f.migrate().unwrap(), 0);
        let config = fs::read_to_string(f.config()).unwrap();
        assert!(config.contains("option note 'synthetic'"));
        assert!(config.contains("option log_size '256'"));
        assert!(config.contains("option conloglevel '6'"));
    }
}
