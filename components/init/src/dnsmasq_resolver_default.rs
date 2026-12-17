//! One-shot migration of the old resolver file name. This changes config
//! data only: it does not read resolver contents or run dnsmasq.
use owrt_uci::Context;
use std::io;

pub const ACTION: &str = "--dnsmasq-resolver-default";
const KEY: &[u8] = b"dhcp.@dnsmasq[0].resolvfile";
const OLD: &[u8] = b"/tmp/resolv.conf.auto";
const NEW: &[u8] = b"/tmp/resolv.conf.d/resolv.conf.auto";

fn migrate(ctx: &mut Context<'_>) -> owrt_uci::Result<bool> {
    crate::uci_defaults::commit_legacy(ctx, KEY, OLD, NEW)
}

pub fn run() -> io::Result<u8> {
    migrate(&mut Context::new())
        .map(|_| 0)
        .map_err(|error| io::Error::other(format!("dnsmasq resolver defaults: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_uci::{Ptr, delta, ops};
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
            let root = std::env::temp_dir().join(format!(
                "owrt-dnsmasq-default-{}-{time}",
                std::process::id()
            ));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            fs::create_dir(fixture.0.join("config")).unwrap();
            fs::create_dir(fixture.0.join("pending")).unwrap();
            fs::write(fixture.config(), body).unwrap();
            fixture
        }

        fn config(&self) -> PathBuf {
            self.0.join("config/dhcp")
        }

        fn context(&self) -> Context<'static> {
            let mut ctx = Context::new();
            ctx.set_confdir(self.0.join("config").to_str().unwrap());
            ctx.set_conf2dir("");
            ctx.delta_path.clear();
            delta::set_savedir(&mut ctx, self.0.join("pending").to_str().unwrap());
            ctx
        }

        fn stage(&self, assignment: &[u8]) {
            let mut ctx = self.context();
            let mut ptr = Ptr::default();
            ops::lookup_ptr(&mut ctx, &mut ptr, Some(assignment), false).unwrap();
            ops::set(&mut ctx, &mut ptr, false).unwrap();
            delta::save(&mut ctx, ptr.p.unwrap()).unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn migrates_the_first_typed_section_and_commits_shared_pending_only_on_a_match() {
        let f = Fixture::new(concat!(
            "config note 'meta'\n option resolvfile '/tmp/resolv.conf.auto'\n",
            "config dnsmasq 'a'\n list resolvfile '/tmp/resolv.conf.auto'\n",
            "config dnsmasq 'b'\n option resolvfile '/tmp/resolv.conf.auto'\n",
        ));
        f.stage(b"dhcp.a.label=tracked-pending");
        assert!(migrate(&mut f.context()).unwrap());
        let file = fs::read_to_string(f.config()).unwrap();
        assert_eq!(file.matches("'/tmp/resolv.conf.auto'").count(), 2);
        assert_eq!(
            file.matches("'/tmp/resolv.conf.d/resolv.conf.auto'")
                .count(),
            1
        );
        assert!(file.contains("tracked-pending"));
        assert!(!migrate(&mut f.context()).unwrap());
        assert_eq!(fs::read_to_string(f.config()).unwrap(), file);
    }

    #[test]
    fn custom_staged_or_multi_values_do_not_change_disk() {
        let old = "config dnsmasq 'a'\n option resolvfile '/tmp/resolv.conf.auto'\n";
        let f = Fixture::new(old);
        f.stage(b"dhcp.a.resolvfile=/tmp/user-resolvers");
        assert!(!migrate(&mut f.context()).unwrap());
        assert_eq!(fs::read_to_string(f.config()).unwrap(), old);

        let multi = "config dnsmasq 'a'\n list resolvfile '/tmp/resolv.conf.auto'\n list resolvfile '/tmp/user-resolvers'\n";
        let f = Fixture::new(multi);
        assert!(!migrate(&mut f.context()).unwrap());
        assert_eq!(fs::read_to_string(f.config()).unwrap(), multi);
    }
}
