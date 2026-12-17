//! Translate the old DHCP release field from the state-inclusive view,
//! but stage changes in ordinary UCI. The enclosing runner commits.
use owrt_uci::{Context, Error, OptionValue, Ptr, Section, delta, file, ops};
use std::io;

pub const ACTION: &str = "--dhcp-release-default";

fn scalar<'a>(section: &'a Section, key: &str) -> owrt_uci::Result<Option<&'a [u8]>> {
    let Some(index) = section.find_option(key) else {
        return Ok(None);
    };
    match &section.options[index].value {
        OptionValue::Str(bytes) => Ok(Some(bytes.as_slice())),
        OptionValue::List(items) => match items.as_slice() {
            [one] => Ok(Some(one.as_slice())),
            _ => Err(Error::Inval),
        },
    }
}

fn plan(sections: &[Section]) -> owrt_uci::Result<Vec<(&str, bool)>> {
    let mut changes = Vec::new();
    for section in sections.iter().filter(|s| s.ty == "interface") {
        if !matches!(scalar(section, "proto"), Ok(Some(b"dhcp"))) {
            continue;
        }
        let Some(old) = scalar(section, "release")? else {
            continue;
        };
        if old.is_empty() {
            continue;
        }
        // Historical flags were numeric. Do not execute shell arithmetic
        // or guess how a symbolic expression or list was meant to behave.
        let old = std::str::from_utf8(old)
            .map_err(|_| Error::Inval)?
            .trim()
            .parse::<i64>()
            .map_err(|_| Error::Inval)?;
        changes.push((section.name.as_str(), old == 0));
    }
    Ok(changes)
}

fn stage(view: &mut Context<'_>, writer: &mut Context<'_>) -> owrt_uci::Result<bool> {
    let index = match file::load(view, "network") {
        Ok(index) => index,
        Err(Error::NotFound) => return Ok(false),
        Err(error) => return Err(error),
    };
    let changes = plan(&view.root[index].sections)?;
    if changes.is_empty() {
        return Ok(false);
    }
    let package = file::load(writer, "network")?;
    for (name, no_release) in changes {
        let Some(section) = writer.root[package]
            .sections
            .iter()
            .find(|s| s.name == name)
        else {
            return Err(Error::NotFound);
        };
        if section.ty != "interface" {
            return Err(Error::Inval);
        }
        let has_release = section.find_option("release").is_some();
        let tuple = format!("network.{name}.norelease={}", u8::from(no_release));
        let mut ptr = Ptr::default();
        ops::lookup_ptr(writer, &mut ptr, Some(tuple.as_bytes()), false)?;
        ops::set(writer, &mut ptr, false)?;
        if has_release {
            let tuple = format!("network.{name}.release");
            let mut ptr = Ptr::default();
            ops::lookup_ptr(writer, &mut ptr, Some(tuple.as_bytes()), false)?;
            ops::delete(writer, &mut ptr, false)?;
        }
    }
    delta::save(writer, package)?;
    Ok(true)
}

pub fn run() -> io::Result<u8> {
    let mut view = Context::new();
    delta::set_savedir(&mut view, "/var/state");
    stage(&mut view, &mut Context::new())
        .map(|_| 0)
        .map_err(|error| io::Error::other(format!("DHCP release defaults: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(body: &str) -> Self {
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir()
                .join(format!("owrt-dhcp-release-{}-{time}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            for dir in ["config", "pending", "state"] {
                fs::create_dir(fixture.0.join(dir)).unwrap();
            }
            fs::write(fixture.config(), body).unwrap();
            fixture
        }

        fn config(&self) -> PathBuf {
            self.0.join("config/network")
        }

        fn context(&self, with_state: bool) -> Context<'static> {
            let mut ctx = Context::new();
            ctx.set_confdir(self.0.join("config").to_str().unwrap());
            ctx.set_conf2dir("");
            ctx.delta_path.clear();
            delta::set_savedir(&mut ctx, self.0.join("pending").to_str().unwrap());
            if with_state {
                delta::set_savedir(&mut ctx, self.0.join("state").to_str().unwrap());
            }
            ctx
        }

        fn edit(&self, key: &[u8], with_state: bool) {
            let mut ctx = self.context(with_state);
            let mut p = Ptr::default();
            ops::lookup_ptr(&mut ctx, &mut p, Some(key), false).unwrap();
            ops::set(&mut ctx, &mut p, false).unwrap();
            delta::save(&mut ctx, p.p.unwrap()).unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn state_overlay_controls_the_inversion_but_is_never_the_write_target() {
        let body = concat!(
            "config interface 'a'\n option proto 'dhcp'\n option release '0'\n",
            "config interface 'b'\n option proto 'dhcp'\n option release '0'\n",
            "config interface 'c'\n option proto 'static'\n option release '1'\n",
        );
        let f = Fixture::new(body);
        f.edit(b"network.a.release=1", true);
        let state = fs::read(f.0.join("state/network")).unwrap();
        assert!(stage(&mut f.context(true), &mut f.context(false)).unwrap());
        assert_eq!(fs::read_to_string(f.config()).unwrap(), body);
        assert_eq!(fs::read(f.0.join("state/network")).unwrap(), state);
        let draft = fs::read_to_string(f.0.join("pending/network")).unwrap();
        assert!(
            draft.contains("network.a.norelease='0'") && draft.contains("network.b.norelease='1'")
        );
        assert!(draft.contains("-network.a.release") && draft.contains("-network.b.release"));
        assert!(!draft.contains("network.c"));
    }

    #[test]
    fn missing_work_and_ambiguous_values_never_commit_or_partially_stage() {
        for (body, malformed) in [
            ("config interface 'a'\n option proto 'static'\n", false),
            (
                "config interface 'a'\n option proto 'dhcp'\n option release '1'\nconfig interface 'b'\n option proto 'dhcp'\n option release 'true'\n",
                true,
            ),
        ] {
            let f = Fixture::new(body);
            f.edit(b"network.a.label=keep-pending", false);
            let path = f.0.join("pending/network");
            let pending = fs::read(&path).unwrap();
            let result = stage(&mut f.context(true), &mut f.context(false));
            assert_eq!(
                result,
                if malformed {
                    Err(Error::Inval)
                } else {
                    Ok(false)
                }
            );
            assert_eq!(fs::read_to_string(f.config()).unwrap(), body);
            assert_eq!(fs::read(path).unwrap(), pending);
        }
    }
}
