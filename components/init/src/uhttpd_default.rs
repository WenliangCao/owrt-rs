//! Publish only ordinary UCI deltas. The existing defaults runner owns
//! the later commit; this applet never starts or reconfigures a live daemon.
use owrt_uci::{Context, Error, OptionValue, Ptr, delta, ops};
use std::io;

pub const ACTION: &str = "--uhttpd-ubus-default";

fn lookup(ctx: &mut Context<'_>, key: &[u8]) -> owrt_uci::Result<Option<Ptr>> {
    let mut ptr = Ptr::default();
    match ops::lookup_ptr(ctx, &mut ptr, Some(key), false) {
        Ok(()) => Ok(ptr.s.is_some().then_some(ptr)),
        Err(Error::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

fn value<'a>(ctx: &'a Context<'_>, ptr: &Ptr) -> Option<&'a OptionValue> {
    Some(&ctx.root[ptr.p?].sections[ptr.s?].options[ptr.o?].value)
}

// 'uci get' returns the same unquoted text for a scalar and a single
// list item. Multiple items are real values even if the items are empty.
fn single(value: &OptionValue) -> Option<&[u8]> {
    match value {
        OptionValue::Str(bytes) => Some(bytes.as_slice()),
        OptionValue::List(items) => match items.as_slice() {
            [one] => Some(one.as_slice()),
            _ => None,
        },
    }
}

fn stage(ctx: &mut Context<'_>) -> owrt_uci::Result<bool> {
    let Some(mut prefix) = lookup(ctx, b"uhttpd.main.ubus_prefix")? else {
        return Ok(false);
    };
    let mut changed = false;
    if value(ctx, &prefix).is_none_or(|v| single(v).is_some_and(<[u8]>::is_empty)) {
        prefix.value = Some(b"/ubus".to_vec());
        ops::set(ctx, &mut prefix, false)?;
        changed = true;
    }
    if let Some(mut socket) = lookup(ctx, b"uhttpd.main.ubus_socket")?
        && value(ctx, &socket).and_then(single) == Some(b"/var/run/ubus.sock".as_slice())
    {
        socket.value = Some(b"/var/run/ubus/ubus.sock".to_vec());
        ops::set(ctx, &mut socket, false)?;
        changed = true;
    }
    if changed {
        delta::save(ctx, prefix.p.ok_or(Error::Inval)?)?;
    }
    Ok(changed)
}

pub fn run() -> io::Result<u8> {
    stage(&mut Context::new())
        .map(|_| 0)
        .map_err(|error| io::Error::other(format!("uhttpd ubus defaults: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_uci::file;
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
                .join(format!("owrt-uhttpd-default-{}-{time}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            fs::create_dir(fixture.0.join("config")).unwrap();
            fs::create_dir(fixture.0.join("pending")).unwrap();
            fs::write(fixture.config(), body).unwrap();
            fixture
        }

        fn config(&self) -> PathBuf {
            self.0.join("config/uhttpd")
        }

        fn context(&self) -> Context<'static> {
            let mut ctx = Context::new();
            ctx.set_confdir(self.0.join("config").to_str().unwrap());
            ctx.set_conf2dir("");
            ctx.delta_path.clear();
            delta::set_savedir(&mut ctx, self.0.join("pending").to_str().unwrap());
            ctx
        }

        fn visible(&self, key: &[u8]) -> Vec<u8> {
            let mut ctx = self.context();
            let ptr = lookup(&mut ctx, key).unwrap().unwrap();
            value(&ctx, &ptr).and_then(single).unwrap().to_vec()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn both_updates_stay_pending_until_an_explicit_outer_commit() {
        let before = "config uhttpd 'main'\n option ubus_socket '/var/run/ubus.sock'\n";
        let f = Fixture::new(before);
        assert!(stage(&mut f.context()).unwrap());
        assert_eq!(fs::read_to_string(f.config()).unwrap(), before);
        assert_eq!(f.visible(b"uhttpd.main.ubus_prefix"), b"/ubus");
        assert_eq!(
            f.visible(b"uhttpd.main.ubus_socket"),
            b"/var/run/ubus/ubus.sock"
        );
        let mut outer = f.context();
        let package = file::load(&mut outer, "uhttpd").unwrap();
        file::commit(&mut outer, package, false).unwrap();
        let data = fs::read_to_string(f.config()).unwrap();
        assert!(data.contains("'/ubus'") && data.contains("'/var/run/ubus/ubus.sock'"));
        assert!(!stage(&mut f.context()).unwrap());
    }

    #[test]
    fn custom_staged_prefix_survives_and_an_absent_main_is_not_created() {
        let f = Fixture::new("config uhttpd 'main'\n option ubus_socket '/var/run/ubus.sock'\n");
        let before = fs::read(f.config()).unwrap();
        let mut ctx = f.context();
        let mut prefix = lookup(&mut ctx, b"uhttpd.main.ubus_prefix")
            .unwrap()
            .unwrap();
        prefix.value = Some(b"/custom".to_vec());
        ops::set(&mut ctx, &mut prefix, false).unwrap();
        delta::save(&mut ctx, prefix.p.unwrap()).unwrap();
        assert!(stage(&mut f.context()).unwrap());
        assert_eq!(f.visible(b"uhttpd.main.ubus_prefix"), b"/custom");
        assert_eq!(
            f.visible(b"uhttpd.main.ubus_socket"),
            b"/var/run/ubus/ubus.sock"
        );
        assert_eq!(fs::read(f.config()).unwrap(), before);

        let other = "config uhttpd 'other'\n option ubus_socket '/var/run/ubus.sock'\n";
        let f = Fixture::new(other);
        assert!(!stage(&mut f.context()).unwrap());
        assert_eq!(fs::read_to_string(f.config()).unwrap(), other);
    }

    #[test]
    fn defaulting_empty_single_value_does_not_replace_an_explicit_list() {
        for (prefix, changed) in [
            (" option ubus_prefix ''\n", true),
            (" list ubus_prefix ''\n", true),
            (" list ubus_prefix ''\n list ubus_prefix ''\n", false),
            (" list ubus_prefix '/custom'\n", false),
        ] {
            let f = Fixture::new(&format!("config uhttpd 'main'\n{prefix}"));
            assert_eq!(stage(&mut f.context()).unwrap(), changed);
            if changed {
                assert_eq!(f.visible(b"uhttpd.main.ubus_prefix"), b"/ubus");
            }
        }
    }
}
