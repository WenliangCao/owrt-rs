//! Keep the installed first-boot guards and kernel identifier sources.
//! These helpers edit UCI defaults; they never assign an address or run DHCP.
use owrt_uci::{Context, Error, OptionValue, Ptr, file, ops};
use std::fs::File;
use std::io::{self, Read};

pub const ULA_ACTION: &str = "--network-ula-default";
pub const DUID_ACTION: &str = "--network-duid-default";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ula,
    Duid,
}

impl Kind {
    fn key(self) -> &'static [u8] {
        match self {
            Self::Ula => b"network.globals.ula_prefix",
            Self::Duid => b"network.globals.dhcp_default_duid",
        }
    }

    fn should_generate(self, configured: Option<&OptionValue>) -> bool {
        match configured {
            None => self == Self::Duid,
            Some(OptionValue::Str(bytes)) => bytes.as_slice() == b"auto",
            Some(OptionValue::List(items)) => {
                matches!(items.as_slice(), [bytes] if bytes.as_slice() == b"auto")
            }
        }
    }
}

fn ula(bytes: [u8; 5]) -> String {
    format!(
        "fd{:02x}:{:x}:{:x}::/48",
        bytes[0],
        u16::from_le_bytes([bytes[1], bytes[2]]),
        u16::from_le_bytes([bytes[3], bytes[4]]),
    )
}

fn duid(raw: &str) -> io::Result<String> {
    let value = raw.trim_end_matches('\n');
    if value.len() != 36
        || !value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err(io::Error::other("invalid kernel UUID"));
    }
    let mut out = String::with_capacity(36);
    out.push_str("0004");
    out.extend(value.chars().filter(|&c| c != '-'));
    Ok(out)
}

fn generate(kind: Kind) -> io::Result<String> {
    match kind {
        Kind::Ula => {
            let mut bytes = [0; 5];
            File::open("/dev/urandom")?.read_exact(&mut bytes)?;
            Ok(ula(bytes))
        }
        Kind::Duid => {
            let mut uuid = String::new();
            File::open("/proc/sys/kernel/random/uuid")?
                .take(64)
                .read_to_string(&mut uuid)?;
            duid(&uuid)
        }
    }
}

fn migrate(
    ctx: &mut Context<'_>,
    kind: Kind,
    generate: impl FnOnce(Kind) -> io::Result<String>,
) -> io::Result<bool> {
    let config_error = |e| io::Error::other(format!("network defaults: {e}"));
    let mut ptr = Ptr::default();
    match ops::lookup_ptr(ctx, &mut ptr, Some(kind.key()), false) {
        Ok(()) => {}
        Err(Error::NotFound) => return Ok(false),
        Err(error) => return Err(config_error(error)),
    }
    let (Some(package), Some(section)) = (ptr.p, ptr.s) else {
        return Ok(false);
    };
    let value = ptr
        .o
        .map(|index| &ctx.root[package].sections[section].options[index].value);
    if !kind.should_generate(value) {
        return Ok(false);
    }
    ptr.value = Some(generate(kind)?.into_bytes());
    ops::set(ctx, &mut ptr, false).map_err(config_error)?;
    file::commit(ctx, package, false).map_err(config_error)?;
    Ok(true)
}

pub fn run(kind: Kind) -> io::Result<u8> {
    migrate(&mut Context::new(), kind, generate).map(|_| 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_uci::delta;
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
                .join(format!("owrt-network-ids-{}-{time}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            fs::create_dir(fixture.0.join("config")).unwrap();
            fs::create_dir(fixture.0.join("pending")).unwrap();
            fs::write(fixture.config(), body).unwrap();
            fixture
        }

        fn config(&self) -> PathBuf {
            self.0.join("config/network")
        }

        fn context(&self) -> Context<'static> {
            let mut ctx = Context::new();
            ctx.set_confdir(self.0.join("config").to_str().unwrap());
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

    const UUID: &str = "12345678-9abc-4def-8012-3456789abcde\n";
    const DUID: &str = "0004123456789abc4def80123456789abcde";

    fn fake(kind: Kind) -> io::Result<String> {
        match kind {
            Kind::Ula => Ok(ula([1, 2, 3, 4, 5])),
            Kind::Duid => duid(UUID),
        }
    }

    #[test]
    fn known_kernel_inputs_reproduce_the_stock_byte_order() {
        assert_eq!(ula([1, 2, 3, 4, 5]), "fd01:302:504::/48");
        assert_eq!(duid(UUID).unwrap(), DUID);
        assert!(duid("not-a-uuid").is_err());
    }

    #[test]
    fn explicitly_auto_is_written_once_and_missing_duid_differs_from_missing_ula() {
        let f = Fixture::new("config globals 'globals'\n option ula_prefix 'auto'\n");
        assert!(migrate(&mut f.context(), Kind::Ula, fake).unwrap());
        assert!(migrate(&mut f.context(), Kind::Duid, fake).unwrap());
        let installed = fs::read_to_string(f.config()).unwrap();
        assert!(installed.contains("fd01:302:504::/48") && installed.contains(DUID));
        for kind in [Kind::Ula, Kind::Duid] {
            assert!(
                !migrate(&mut f.context(), kind, |_| panic!("unexpected source read")).unwrap()
            );
        }
        assert_eq!(fs::read_to_string(f.config()).unwrap(), installed);

        let absent = Fixture::new("config globals 'globals'\n");
        assert!(
            !migrate(&mut absent.context(), Kind::Ula, |_| panic!(
                "unexpected source read"
            ))
            .unwrap()
        );
        assert!(migrate(&mut absent.context(), Kind::Duid, fake).unwrap());
        let no_globals = Fixture::new("config interface 'lan'\n");
        assert!(
            !migrate(&mut no_globals.context(), Kind::Duid, |_| panic!(
                "unexpected source read"
            ))
            .unwrap()
        );
    }
}
