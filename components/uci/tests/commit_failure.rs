//! A failed commit must leave the saved draft available for the next attempt.
use owrt_uci::{delta, file, Context, Error};
use std::fs;
use std::path::PathBuf;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn failed_staging_keeps_delta_and_retry_applies_it_once() {
    let f =
        Fixture(std::env::temp_dir().join(format!("uci-commit-failure-{}", std::process::id())));
    fs::create_dir_all(f.0.join("config")).unwrap();
    fs::create_dir_all(f.0.join("delta")).unwrap();
    let original = b"config x 's'\n list values 'old'\n";
    let draft = b"|sample.s.values='new'\n";
    fs::write(f.0.join("config/sample"), original).unwrap();
    fs::write(f.0.join("delta/sample"), draft).unwrap();
    let mut ctx = Context::new();
    ctx.set_confdir(f.0.join("config").to_str().unwrap());
    ctx.set_conf2dir("");
    ctx.delta_path.clear();
    delta::set_savedir(&mut ctx, f.0.join("delta").to_str().unwrap());
    let pidx = file::load(&mut ctx, "sample").unwrap();

    // The existing configuration can still be opened and locked, but the
    // staging directory cannot create a temporary file. This works as root too.
    ctx.set_confdir(f.0.join("missing").to_str().unwrap());
    assert_eq!(file::commit(&mut ctx, pidx, false), Err(Error::Io));
    assert_eq!(fs::read(f.0.join("config/sample")).unwrap(), original);
    assert_eq!(fs::read(f.0.join("delta/sample")).unwrap(), draft);

    ctx.set_confdir(f.0.join("config").to_str().unwrap());
    file::commit(&mut ctx, pidx, false).unwrap();
    assert!(fs::read(f.0.join("delta/sample")).unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(f.0.join("config/sample")).unwrap(),
        "\nconfig x 's'\n\tlist values 'old'\n\tlist values 'new'\n\n"
    );
}

#[test]
fn failed_refresh_preserves_the_callers_package_slot_for_retry() {
    for commit in [true, false] {
        let f = Fixture(
            std::env::temp_dir().join(format!("uci-refresh-{}-{commit}", std::process::id())),
        );
        fs::create_dir_all(f.0.join("config")).unwrap();
        fs::create_dir(f.0.join("delta")).unwrap();
        let base = f.0.join("config/sample");
        let draft = f.0.join("delta/sample");
        let original = b"config x 's'\n list values 'old'\n";
        fs::write(&base, original).unwrap();
        fs::write(f.0.join("config/other"), b"config y 'neighbor'\n").unwrap();
        fs::write(&draft, b"|sample.s.values='new'\n").unwrap();
        let mut ctx = Context::new();
        ctx.set_confdir(f.0.join("config").to_str().unwrap());
        ctx.set_conf2dir("");
        ctx.delta_path.clear();
        delta::set_savedir(&mut ctx, f.0.join("delta").to_str().unwrap());
        let index = file::load(&mut ctx, "sample").unwrap();
        let neighbor = file::load(&mut ctx, "other").unwrap();
        let mut ptr = owrt_uci::Ptr::default();
        owrt_uci::ops::lookup_ptr(&mut ctx, &mut ptr, Some(b"sample"), true).unwrap();
        let before = ctx.root.clone();
        let mut refresh = |ctx: &mut Context| {
            if commit {
                file::commit(ctx, index, false)
            } else {
                delta::revert(ctx, &mut ptr)
            }
        };
        fs::write(&base, b"config x 's'\nnot-a-directive\n").unwrap();
        assert_eq!(refresh(&mut ctx), Err(Error::Parse));
        assert_eq!(ctx.root, before, "commit={commit}");
        fs::write(&base, original).unwrap();
        refresh(&mut ctx).unwrap();
        assert_eq!(ctx.root[neighbor], before[neighbor]);
        assert_eq!(ctx.root[index].name, "sample");
        assert!(fs::read(&draft).unwrap().is_empty());
        if commit {
            assert_eq!(
                fs::read(&base).unwrap(),
                b"\nconfig x 's'\n\tlist values 'old'\n\tlist values 'new'\n\n"
            );
        } else {
            assert_eq!(fs::read(&base).unwrap(), original);
        }
    }
}

#[test]
fn failed_draft_replay_retains_the_overlay_package_and_prior_view() {
    let f =
        Fixture(std::env::temp_dir().join(format!("uci-refresh-overlay-{}", std::process::id())));
    fs::create_dir_all(f.0.join("override")).unwrap();
    fs::create_dir(f.0.join("delta")).unwrap();
    let base = f.0.join("override/sample");
    let draft = f.0.join("delta/sample");
    let original = b"config x 's'\n list values 'old'\n";
    fs::write(&base, original).unwrap();
    fs::write(&draft, b"|sample.s.values='new'\n").unwrap();
    let mut ctx = Context::new();
    ctx.set_confdir(f.0.join("absent").to_str().unwrap());
    ctx.set_conf2dir(f.0.join("override").to_str().unwrap());
    ctx.delta_path.clear();
    delta::set_savedir(&mut ctx, f.0.join("delta").to_str().unwrap());
    let index = file::load(&mut ctx, "sample").unwrap();
    let before = ctx.root.clone();

    let parked = f.0.join("parked");
    fs::rename(&draft, &parked).unwrap();
    fs::create_dir(&draft).unwrap();
    assert_eq!(file::commit(&mut ctx, index, false), Err(Error::Io));
    assert_eq!(ctx.root, before);
    assert_eq!(fs::read(&base).unwrap(), original);
    fs::remove_dir(&draft).unwrap();
    fs::rename(&parked, &draft).unwrap();
    file::commit(&mut ctx, index, false).unwrap();
    assert!(ctx.root[index].uses_conf2);
    // A second refresh must still stage in the override directory.
    fs::write(&draft, b"|sample.s.values='again'\n").unwrap();
    file::commit(&mut ctx, index, false).unwrap();
    assert_eq!(
        fs::read(&base).unwrap(),
        b"\nconfig x 's'\n\tlist values 'old'\n\tlist values 'new'\n\tlist values 'again'\n\n"
    );
}

#[test]
fn revert_does_not_consume_or_hide_an_unopenable_draft() {
    let f = Fixture(
        std::env::temp_dir().join(format!("uci-revert-unavailable-{}", std::process::id())),
    );
    fs::create_dir_all(f.0.join("config")).unwrap();
    fs::create_dir(f.0.join("delta")).unwrap();
    let draft = f.0.join("delta/sample");
    fs::write(f.0.join("config/sample"), b"config x 's'\n").unwrap();
    fs::write(&draft, b"|sample.s.values='new'\n").unwrap();
    let mut ctx = Context::new();
    ctx.set_confdir(f.0.join("config").to_str().unwrap());
    ctx.set_conf2dir("");
    ctx.delta_path.clear();
    delta::set_savedir(&mut ctx, f.0.join("delta").to_str().unwrap());
    let mut ptr = owrt_uci::Ptr::default();
    owrt_uci::ops::lookup_ptr(&mut ctx, &mut ptr, Some(b"sample"), true).unwrap();
    let before = ctx.root.clone();
    let parked = f.0.join("parked");
    fs::rename(&draft, &parked).unwrap();
    fs::create_dir(&draft).unwrap();
    assert_eq!(delta::revert(&mut ctx, &mut ptr), Err(Error::Io));
    assert_eq!(ctx.root, before);
    fs::remove_dir(&draft).unwrap();
    fs::rename(&parked, &draft).unwrap();
    delta::revert(&mut ctx, &mut ptr).unwrap();
    assert!(fs::read(&draft).unwrap().is_empty());
    assert!(ctx.root[ptr.p.unwrap()].sections[0].options.is_empty());
}
