//! Package default for Bootstrap; no HTTP path calls this entry.
use owrt_uci::{Context, Error, Ptr, file, ops};
use std::io;

pub const ENTRY: &str = "/usr/libexec/luci-bootstrap-default";
const BASE: &[u8] = b"/luci-static/bootstrap";

fn set_missing(ctx: &mut Context<'_>, key: &[u8], value: &[u8]) -> owrt_uci::Result<bool> {
    let mut ptr = Ptr::default();
    ops::lookup_ptr(ctx, &mut ptr, Some(key), false)?;
    if ptr.o.is_some() {
        return Ok(false);
    }
    // Preserve the original media default decision even on an incomplete
    // package, but never invent the missing section's type.
    if ptr.s.is_some() {
        ptr.value = Some(value.to_vec());
        ops::set(ctx, &mut ptr, false)?;
    }
    Ok(true)
}

fn configure(ctx: &mut Context<'_>, upgrading: bool) -> owrt_uci::Result<()> {
    let mut package = Ptr::default();
    match ops::lookup_ptr(ctx, &mut package, Some(b"luci"), false) {
        Ok(()) => {}
        Err(Error::NotFound) => return Ok(()),
        Err(error) => return Err(error),
    }
    let package = package.p.ok_or(Error::NotFound)?;
    let base_missing = set_missing(ctx, b"luci.themes.Bootstrap", BASE)?;
    let mut changed = base_missing;
    if base_missing && !upgrading {
        changed |= set_missing(ctx, b"luci.main.mediaurlbase", BASE)?;
    }
    changed |= set_missing(
        ctx,
        b"luci.themes.BootstrapDark",
        b"/luci-static/bootstrap-dark",
    )?;
    changed |= set_missing(
        ctx,
        b"luci.themes.BootstrapLight",
        b"/luci-static/bootstrap-light",
    )?;
    if changed {
        file::commit(ctx, package, false)?;
    }
    Ok(())
}

pub fn run() -> io::Result<()> {
    configure(
        &mut Context::new(),
        std::env::var_os("PKG_UPGRADE").is_some_and(|value| value == "1"),
    )
    .map_err(|error| io::Error::other(format!("Bootstrap defaults: {error}")))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use owrt_uci::delta;
    use std::{fs, path::PathBuf, time::SystemTime};

    pub(crate) struct Fixture(PathBuf);

    impl Fixture {
        pub(crate) fn new(body: &str) -> Self {
            let time = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root =
                std::env::temp_dir().join(format!("luci-bootstrap-{}-{time}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            fs::create_dir(fixture.0.join("pending")).unwrap();
            fs::write(fixture.0.join("luci"), body).unwrap();
            fixture
        }

        pub(crate) fn committed(&self) -> String {
            fs::read_to_string(self.0.join("luci")).unwrap()
        }

        pub(crate) fn context(&self) -> Context<'static> {
            let mut ctx = Context::new();
            ctx.set_confdir(self.0.to_str().unwrap());
            ctx.set_conf2dir("");
            ctx.delta_path.clear();
            delta::set_savedir(&mut ctx, self.0.join("pending").to_str().unwrap());
            ctx
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn install_upgrade_custom_list_and_incomplete_config() {
        let cases = [
            (
                "config core main\nconfig internal themes\n",
                false,
                Some(BASE),
                true,
            ),
            (
                "config core main\nconfig internal themes\n",
                true,
                None,
                true,
            ),
            (
                "config core main\nconfig internal themes\n list Bootstrap '/one'\n list Bootstrap '/two'\n option BootstrapDark '/dark'\n",
                false,
                None,
                true,
            ),
            (
                "config core main\n option mediaurlbase '/custom'\nconfig internal themes\n",
                false,
                Some(b"/custom".as_slice()),
                true,
            ),
            ("config core main\n", false, Some(BASE), false),
        ];
        for (body, upgrading, media, themes) in cases {
            let fixture = Fixture::new(body);
            configure(&mut fixture.context(), upgrading).unwrap();
            let mut read = fixture.context();
            for (key, expected) in [
                (b"luci.main.mediaurlbase".as_slice(), media),
                (
                    b"luci.themes.BootstrapLight",
                    themes.then_some(b"/luci-static/bootstrap-light".as_slice()),
                ),
            ] {
                let mut ptr = Ptr::default();
                ops::lookup_ptr(&mut read, &mut ptr, Some(key), false).unwrap();
                let got = ptr.o.map(|option| {
                    &read.root[ptr.p.unwrap()].sections[ptr.s.unwrap()].options[option].value
                });
                assert_eq!(
                    got,
                    expected
                        .map(|value| owrt_uci::OptionValue::Str(value.into()))
                        .as_ref()
                );
            }
            if body.contains("/one") {
                let saved = fixture.committed();
                assert!(
                    saved.contains("list Bootstrap '/one'")
                        && saved.contains("list Bootstrap '/two'")
                );
                assert!(saved.contains("option BootstrapDark '/dark'"));
            }
        }
    }

    #[test]
    fn commits_shared_pending_only_when_defaults_are_missing() {
        let fixture = Fixture::new("config core main\nconfig internal themes\n");
        for (assignment, expect_commit) in [
            (b"luci.main.probe=first".as_slice(), true),
            (b"luci.main.probe=second", false),
        ] {
            let mut context = fixture.context();
            let mut ptr = Ptr::default();
            ops::lookup_ptr(&mut context, &mut ptr, Some(assignment), false).unwrap();
            ops::set(&mut context, &mut ptr, false).unwrap();
            delta::save(&mut context, ptr.p.unwrap()).unwrap();
            configure(&mut fixture.context(), false).unwrap();
            let saved = fixture.committed();
            assert!(saved.contains("probe 'first'"));
            assert!(!saved.contains("probe 'second'"));
            let pending = fs::read(fixture.0.join("pending/luci")).unwrap_or_default();
            assert_eq!(pending.is_empty(), expect_commit);
        }
    }
}
