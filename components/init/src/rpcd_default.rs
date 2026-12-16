//! One fixed first-boot UCI migration. Socket lookup stays independent of
//! process state; neither an existing rpcd instance nor ubus is contacted.
use owrt_uci::{Context, Error, OptionValue, Ptr, file, ops};
use std::io;

pub const ACTION: &str = "--rpcd-socket-default";
const KEY: &[u8] = b"rpcd.@rpcd[0].socket";
const OLD: &[u8] = b"/var/run/ubus.sock";
const NEW: &[u8] = b"/var/run/ubus/ubus.sock";

fn migrate(ctx: &mut Context<'_>) -> owrt_uci::Result<bool> {
    let mut ptr = Ptr::default();
    match ops::lookup_ptr(ctx, &mut ptr, Some(KEY), true) {
        Ok(()) => {}
        Err(Error::NotFound) => return Ok(false),
        Err(error) => return Err(error),
    }
    let (Some(package), Some(section), Some(option)) = (ptr.p, ptr.s, ptr.o) else {
        return Ok(false);
    };
    let value = &ctx.root[package].sections[section].options[option].value;
    let legacy = match value {
        OptionValue::Str(value) => value.as_slice() == OLD,
        OptionValue::List(values) => {
            matches!(values.as_slice(), [value] if value.as_slice() == OLD)
        }
    };
    if !legacy {
        return Ok(false);
    }
    ptr.value = Some(NEW.to_vec());
    ops::set(ctx, &mut ptr, false)?;
    // Saving and replaying the standard pending package is part of the old
    // hook's contract. Neither invent a private committed snapshot nor flush
    // unrelated pending values on an already migrated/custom configuration.
    file::commit(ctx, package, false)?;
    Ok(true)
}

pub fn run() -> io::Result<u8> {
    migrate(&mut Context::new())
        .map(|_| 0)
        .map_err(|error| io::Error::other(format!("rpcd socket migration: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_uci::delta;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir()
                .join(format!("owrt-rpcd-default-{}-{time}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            fs::create_dir(fixture.0.join("conf")).unwrap();
            fs::create_dir(fixture.0.join("pending")).unwrap();
            fixture
        }

        fn context(&self) -> Context<'static> {
            let mut ctx = Context::new();
            ctx.set_confdir(self.0.join("conf").to_str().unwrap());
            ctx.set_conf2dir("");
            ctx.delta_path.clear();
            delta::set_savedir(&mut ctx, self.0.join("pending").to_str().unwrap());
            ctx
        }

        fn seed(&self, first: Option<&str>) {
            let first = first.map_or_else(String::new, |s| format!(" option socket '{s}'\n"));
            let body = format!(
                "config note 'meta'\n option socket '/var/run/ubus.sock'\nconfig rpcd 'a'\n{first}config rpcd 'b'\n option socket '/var/run/ubus.sock'\n"
            );
            fs::write(self.0.join("conf/rpcd"), body).unwrap();
        }

        fn pending(&self) {
            self.stage(b"rpcd.a.label=tracked-pending");
        }

        fn stage(&self, assignment: &[u8]) {
            let mut ctx = self.context();
            let mut ptr = Ptr::default();
            ops::lookup_ptr(&mut ctx, &mut ptr, Some(assignment), false).unwrap();
            ops::set(&mut ctx, &mut ptr, false).unwrap();
            delta::save(&mut ctx, ptr.p.unwrap()).unwrap();
        }

        fn read(&self, tuple: &[u8]) -> Option<Vec<u8>> {
            let mut ctx = self.context();
            let mut ptr = Ptr::default();
            ops::lookup_ptr(&mut ctx, &mut ptr, Some(tuple), true).ok()?;
            let value = &ctx.root[ptr.p?].sections[ptr.s?].options[ptr.o?].value;
            if let OptionValue::Str(value) = value {
                Some(value.as_slice().to_vec())
            } else {
                None
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_first_rpcd_migrates_and_standard_pending_is_replayed() {
        let f = Fixture::new();
        f.seed(Some("/var/run/ubus.sock"));
        f.pending();
        assert!(migrate(&mut f.context()).unwrap());
        assert_eq!(f.read(b"rpcd.a.socket").as_deref(), Some(NEW));
        assert_eq!(f.read(b"rpcd.b.socket").as_deref(), Some(OLD));
        assert_eq!(f.read(b"rpcd.meta.socket").as_deref(), Some(OLD));
        let path = f.0.join("conf/rpcd");
        let saved = fs::read(&path).unwrap();
        assert!(String::from_utf8_lossy(&saved).contains("tracked-pending"));
        assert!(!migrate(&mut f.context()).unwrap());
        assert_eq!(fs::read(path).unwrap(), saved);
    }

    #[test]
    fn only_a_single_legacy_list_item_is_equivalent_to_the_old_scalar() {
        for (extra, changed) in [("", true), (" list socket '/var/run/user.sock'\n", false)] {
            let f = Fixture::new();
            let p = f.0.join("conf/rpcd");
            let body = format!("config rpcd 'a'\n list socket '/var/run/ubus.sock'\n{extra}");
            fs::write(&p, &body).unwrap();
            assert_eq!(migrate(&mut f.context()).unwrap(), changed);
            if changed {
                assert_eq!(f.read(b"rpcd.a.socket").as_deref(), Some(NEW));
            } else {
                assert_eq!(fs::read_to_string(p).unwrap(), body);
            }
        }
    }

    #[test]
    fn staged_socket_controls_the_guard_not_just_the_base_file() {
        let custom = "/var/run/user-ubus.sock";
        let f = Fixture::new();
        f.seed(Some("/var/run/ubus.sock"));
        f.stage(b"rpcd.a.socket=/var/run/user-ubus.sock");
        let p = f.0.join("conf/rpcd");
        let before = fs::read(&p).unwrap();
        assert!(!migrate(&mut f.context()).unwrap());
        assert_eq!(fs::read(&p).unwrap(), before);
        assert_eq!(f.read(b"rpcd.a.socket").as_deref(), Some(custom.as_bytes()));

        let f = Fixture::new();
        f.seed(Some(custom));
        f.stage(b"rpcd.a.socket=/var/run/ubus.sock");
        assert!(migrate(&mut f.context()).unwrap());
        assert_eq!(f.read(b"rpcd.a.socket").as_deref(), Some(NEW));
        assert!(
            fs::read_to_string(f.0.join("conf/rpcd"))
                .unwrap()
                .contains("/var/run/ubus/ubus.sock")
        );
    }

    #[test]
    fn custom_missing_and_new_sockets_leave_unrelated_pending_untouched() {
        for first in [
            Some("/tmp/private-ubus.sock"),
            None,
            Some("/var/run/ubus/ubus.sock"),
        ] {
            let f = Fixture::new();
            f.seed(first);
            f.pending();
            let path = f.0.join("conf/rpcd");
            let before = fs::read(&path).unwrap();
            assert!(!migrate(&mut f.context()).unwrap());
            assert_eq!(fs::read(path).unwrap(), before);
            assert_eq!(
                f.read(b"rpcd.a.label").as_deref(),
                Some(b"tracked-pending".as_slice())
            );
        }
    }
}
