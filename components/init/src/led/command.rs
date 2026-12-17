//! The public LED command changes one matching brightness attribute. Unlike
//! the init entry it does not change triggers or publish restoration state.

use super::{Led, name};
use owrt_uci::{Context, Section, context::FLAG_STRICT, delta, file};
use std::ffi::OsString;
use std::io::{self, Error};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn set_brightness(
    root: &Path,
    sections: &[Section],
    selector: &str,
    brightness: &str,
) -> io::Result<bool> {
    for section in sections {
        let label = crate::config::get(Some(section), "name", "");
        let device = crate::config::get(Some(section), "sysfs", "");
        if selector != label && selector != device {
            continue;
        }
        let led = Led(root.join(name(device)?));
        if selector == label || led.0.try_exists()? {
            led.write("brightness", brightness)?;
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn run(mut args: impl Iterator<Item = OsString>) -> io::Result<u8> {
    let action = args.next().and_then(|a| a.into_string().ok());
    let brightness = match action.as_deref() {
        Some("set") => "1",
        Some("clear") => "0",
        _ => return Ok(1),
    };
    let Some(selector) = args
        .next()
        .and_then(|a| a.into_string().ok())
        .filter(|s| !s.is_empty())
    else {
        return Ok(1);
    };
    if std::env::var_os("IPKG_INSTROOT").is_some_and(|v| !v.is_empty()) {
        return Ok(1);
    }
    let dir = std::env::var("UCI_CONFIG_DIR").ok();
    let sections = load_system(dir.as_deref(), "/var/state")?;
    set_brightness(
        Path::new("/sys/class/leds"),
        &sections,
        &selector,
        brightness,
    )
    .map(|found| u8::from(!found))
}

fn load_system(dir: Option<&str>, state: &str) -> io::Result<Vec<Section>> {
    let cancelled = AtomicBool::new(false);
    let mut ctx = Context::new();
    ctx.flags &= !FLAG_STRICT;
    ctx.set_io_budget(Duration::from_secs(5), &cancelled);
    if let Some(dir) = dir.filter(|s| !s.is_empty()) {
        ctx.set_confdir(dir);
    }
    // functions.sh sets LOAD_STATE=1 when sourced, irrespective of the
    // caller's environment. Keep the saved UCI state overlay after base.
    delta::set_savedir(&mut ctx, state);
    let index = match file::load(&mut ctx, "system") {
        Ok(index) => index,
        Err(owrt_uci::Error::NotFound) => return Ok(Vec::new()),
        Err(e) => {
            return Err(Error::other(format!(
                "unable to load system: {}",
                e.strerror()
            )));
        }
    };
    Ok(ctx.root.remove(index).sections)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_uci::{Opt, OptionValue};
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn alternate_configuration_still_loads_saved_state() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("owrt-led-uci-{}", std::process::id()));
        fs::create_dir(&root)?;
        let state = root.join("state");
        fs::create_dir(&state)?;
        fs::write(
            root.join("system"),
            "config led 'fixture'\n option sysfs 'front'\n",
        )?;
        fs::write(state.join("system"), "system.fixture.sysfs='rear'\n")?;
        let sections = load_system(root.to_str(), state.to_str().unwrap())?;
        assert_eq!(crate::config::get(sections.first(), "sysfs", ""), "rear");
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn only_first_matching_led_is_written() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("owrt-led-command-{}", std::process::id()));
        fs::create_dir(&root)?;
        for id in ["front", "rear", "missing"] {
            fs::create_dir(root.join(id))?;
        }
        fs::write(root.join("front/brightness"), "0\n")?;
        fs::write(root.join("rear/brightness"), "0\n")?;
        fs::write(root.join("front/trigger"), "timer\n")?;
        symlink(
            root.join("rear/brightness"),
            root.join("missing/brightness"),
        )?;
        let section = |label: &str, id: &str| Section {
            name: id.into(),
            ty: "led".into(),
            anonymous: false,
            options: [("name", label), ("sysfs", id)]
                .into_iter()
                .map(|(key, value)| Opt {
                    name: key.into(),
                    value: OptionValue::Str(value.as_bytes().into()),
                })
                .collect(),
        };
        let sections = [
            section("Kitchen", "front"),
            section("Kitchen", "rear"),
            section("Unavailable", "missing"),
        ];
        assert!(set_brightness(&root, &sections, "Kitchen", "1")?);
        assert_eq!(fs::read(root.join("front/brightness"))?, b"1\n");
        assert_eq!(fs::read(root.join("rear/brightness"))?, b"0\n");
        assert_eq!(fs::read(root.join("front/trigger"))?, b"timer\n");
        assert!(set_brightness(&root, &sections, "front", "0")?);
        assert_eq!(fs::read(root.join("front/brightness"))?, b"0\n");
        assert!(!set_brightness(&root, &sections, "Unknown", "1")?);
        assert!(set_brightness(&root, &sections, "Unavailable", "1").is_err());
        fs::remove_file(root.join("missing/brightness"))?;
        assert!(set_brightness(&root, &sections, "Unavailable", "1").is_err());
        assert!(!root.join("missing/brightness").exists());
        assert_eq!(fs::read(root.join("rear/brightness"))?, b"0\n");
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
