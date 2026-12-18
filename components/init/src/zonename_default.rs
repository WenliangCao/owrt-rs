//! Correct the spelling of legacy scalar time-zone identifiers. The
//! defaults runner owns persistence; no clock or time-zone file is touched.
use owrt_uci::{Context, Error, OptionValue, Ptr, delta, ops};
use std::io;

pub const ACTION: &str = "--zonename-default";

fn normalize(value: &OptionValue) -> Option<Vec<u8>> {
    let OptionValue::Str(bytes) = value else {
        return None;
    };
    bytes.contains(&b' ').then(|| {
        bytes
            .iter()
            .map(|&byte| if byte == b' ' { b'_' } else { byte })
            .collect()
    })
}

fn stage(ctx: &mut Context<'_>) -> owrt_uci::Result<bool> {
    let mut ptr = Ptr::default();
    match ops::lookup_ptr(ctx, &mut ptr, Some(b"system.@system[0].zonename"), true) {
        Ok(()) => {}
        Err(Error::NotFound) => return Ok(false),
        Err(error) => return Err(error),
    }
    let (Some(package), Some(section), Some(option)) = (ptr.p, ptr.s, ptr.o) else {
        return Ok(false);
    };
    let value = &ctx.root[package].sections[section].options[option].value;
    let Some(next) = normalize(value) else {
        return Ok(false);
    };
    ptr.value = Some(next);
    ops::set(ctx, &mut ptr, false)?;
    delta::save(ctx, package)?;
    Ok(true)
}

pub fn run() -> io::Result<u8> {
    stage(&mut Context::new())
        .map(|_| 0)
        .map_err(|error| io::Error::other(format!("system zonename defaults: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn only_spaces_in_scalar_values_are_transformed() {
        for (src, want) in [
            ("Europe  Berlin", Some(b"Europe__Berlin".as_slice())),
            ("Europe/Berlin", None),
            ("Europe\tBerlin", None),
            ("", None),
        ] {
            assert_eq!(normalize(&OptionValue::Str(src.into())).as_deref(), want);
        }
        let list = OptionValue::List(vec!["Europe Berlin".into(), "Keep".into()]);
        assert!(normalize(&list).is_none());
        let singleton = OptionValue::List(vec!["Europe Berlin".into()]);
        assert!(normalize(&singleton).is_none());
    }

    #[test]
    fn first_typed_section_is_staged_and_the_underlying_file_is_unchanged() {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let parent =
            std::env::temp_dir().join(format!("owrt-zonename-{}-{time}", std::process::id()));
        fs::create_dir(&parent).unwrap();
        let root = Cleanup(parent);
        let config = root.0.join("config");
        let pending = root.0.join("pending");
        fs::create_dir(&config).unwrap();
        fs::create_dir(&pending).unwrap();
        let body = concat!(
            "config note 'meta'\n option zonename 'do not change'\n",
            "config system 'a'\n option zonename 'Europe  Berlin'\n",
            "config system 'b'\n option zonename 'keep this too'\n",
        );
        let file = config.join("system");
        fs::write(&file, body).unwrap();
        let mut ctx = Context::new();
        ctx.set_confdir(config.to_str().unwrap());
        ctx.set_conf2dir("");
        ctx.delta_path.clear();
        delta::set_savedir(&mut ctx, pending.to_str().unwrap());
        assert!(stage(&mut ctx).unwrap());
        assert!(!stage(&mut ctx).unwrap());
        assert_eq!(fs::read_to_string(file).unwrap(), body);
        let delta = fs::read_to_string(pending.join("system")).unwrap();
        assert_eq!(delta.lines().count(), 1);
        assert!(delta.contains("system.a.zonename") && delta.contains("Europe__Berlin"));
    }

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
