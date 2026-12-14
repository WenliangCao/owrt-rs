//! Parse only launcher options. Everything after "--" or the first positional
//! argument belongs to the child, including non-UTF-8 argv.
use crate::{
    Result, bad,
    namespace::{Kind, Namespaces},
    policy::{absolute, component},
};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const HELP: &str = "ujail <options> -- <binary> <params ...>
  -d NUM debug level    -n NAME jail name   -e VAR import environment
  -C FILE capabilities  -S FILE seccomp    -c no new privileges
  -h HOSTNAME UTS   -N network   -f user   -F cgroup   -j PID:NS[,NS]
  -r PATH[:DEST] read-only bind   -w PATH[:DEST] writable bind
  -p /proc   -s /sys   -l /dev/log   -u ubus   -D udebug   -o read-only root
  -U USER   -G GROUP   -R ROOTFS   -O OVERLAY   -T TEMP_SIZE
  -J BUNDLE OCI   -i start now   -y console   -P PIDFILE   -t TERM_SECONDS
  -E require jail (native setup always fails closed)
Namespaces alone do not restrict root capabilities. Supply a suitable policy.";

#[derive(Debug)]
pub struct Bind {
    pub source: PathBuf,
    pub target: PathBuf,
    pub readonly: bool,
    pub required: bool,
}
impl Bind {
    fn parse(arg: &OsStr, readonly: bool) -> Result<Self> {
        let mut parts = arg.as_bytes().splitn(2, |&c| c == b':');
        let source = absolute(Path::new(OsStr::from_bytes(
            parts.next().unwrap_or_default(),
        )))?;
        let target = match parts.next() {
            Some(part) => absolute(Path::new(OsStr::from_bytes(part)))?,
            None => source.clone(),
        };
        if target == Path::new("/") {
            return Err(bad("use -R for rootfs"));
        }
        Ok(Self {
            source,
            target,
            readonly,
            required: false,
        })
    }
    pub fn same(path: &str, readonly: bool, required: bool) -> Self {
        Self {
            source: path.into(),
            target: path.into(),
            readonly,
            required,
        }
    }
}
#[derive(Debug)]
pub enum Overlay {
    Persistent(PathBuf),
    Temporary(String),
}
#[derive(Default, Debug)]
pub struct Args {
    pub ns: Namespaces,
    pub debug: u32,
    pub timeout: Duration,
    pub name: Option<String>,
    pub hostname: Option<String>,
    pub passwd: Option<String>,
    pub group: Option<String>,
    pub pidfile: Option<PathBuf>,
    pub bundle: Option<PathBuf>,
    pub caps: Option<PathBuf>,
    pub filter: Option<PathBuf>,
    pub no_new_privs: bool,
    pub console: bool,
    pub immediate: bool,
    pub root: Option<PathBuf>,
    pub readonly: bool,
    pub overlay: Option<Overlay>,
    pub procfs: bool,
    pub sysfs: bool,
    pub binds: Vec<Bind>,
    pub imports: Vec<OsString>,
    pub argv: Vec<OsString>,
}

fn text(v: &OsStr) -> Result<&str> {
    v.to_str().ok_or_else(|| bad("expected UTF-8 argument"))
}
fn number(v: &OsStr) -> Result<u32> {
    text(v)?
        .parse()
        .map_err(|_| bad("expected positive integer or zero"))
}
fn once<T>(field: &mut Option<T>, value: T) -> Result<()> {
    if field.replace(value).is_some() {
        return Err(bad("conflicting policy options"));
    }
    Ok(())
}
fn temp_size(s: &str) -> Result<String> {
    let n = s
        .strip_suffix(['m', 'M', 'k', 'K', 'g', 'G', '%'])
        .unwrap_or(s);
    if s.len() > 8
        || !n.bytes().all(|b| b.is_ascii_digit())
        || n.is_empty()
        || n.bytes().all(|b| b == b'0')
    {
        return Err(bad("invalid overlay size"));
    }
    Ok(s.into())
}

pub fn parse(input: impl IntoIterator<Item = OsString>) -> Result<Args> {
    let mut args = Args {
        timeout: Duration::from_secs(5),
        ..Default::default()
    };
    let mut it = input.into_iter();
    while let Some(word) = it.next() {
        let bytes = word.as_bytes();
        if bytes == b"--" {
            break;
        }
        if bytes.first() != Some(&b'-') || bytes.len() == 1 {
            args.argv.push(word);
            break;
        }
        let mut rest = &bytes[1..];
        while let Some((&ch, tail)) = rest.split_first() {
            rest = tail;
            let opt = if b"CdeGhjJnOPrRSTUtw".contains(&ch) {
                if tail.is_empty() {
                    it.next().ok_or_else(|| bad("missing option argument"))?
                } else {
                    rest = &[];
                    OsStr::from_bytes(tail).to_owned()
                }
            } else {
                OsString::new()
            };
            if b"prwsoulDROT".contains(&ch) {
                args.ns.create(Kind::Mount)?;
            }
            match ch {
                b'C' => once(&mut args.caps, opt.into())?,
                b'S' => once(&mut args.filter, opt.into())?,
                b'd' => args.debug = number(&opt)?,
                b't' => args.timeout = Duration::from_secs(number(&opt)?.into()),
                b'e' => {
                    if opt.is_empty() || opt.as_bytes().contains(&b'=') {
                        return Err(bad("bad variable name"));
                    }
                    args.imports.push(opt);
                }
                b'n' => once(&mut args.name, component(text(&opt)?)?.into())?,
                b'U' => once(&mut args.passwd, text(&opt)?.into())?,
                b'G' => once(&mut args.group, text(&opt)?.into())?,
                b'P' => once(&mut args.pidfile, absolute(Path::new(&opt))?)?,
                b'J' => once(&mut args.bundle, opt.into())?,
                b'R' => once(&mut args.root, opt.into())?,
                b'O' => once(&mut args.overlay, Overlay::Persistent(opt.into()))?,
                b'T' => once(
                    &mut args.overlay,
                    Overlay::Temporary(temp_size(text(&opt)?)?),
                )?,
                b'r' | b'w' => args.binds.push(Bind::parse(&opt, ch == b'r')?),
                b'l' => args.binds.push(Bind::same("/dev/log", false, true)),
                b'u' => args
                    .binds
                    .push(Bind::same("/var/run/ubus/ubus.sock", false, true)),
                b'D' => args
                    .binds
                    .push(Bind::same("/var/run/udebug.sock", false, false)),
                b'p' => args.procfs = true,
                b's' => args.sysfs = true,
                b'o' => args.readonly = true,
                b'N' => args.ns.create(Kind::Net)?,
                b'f' => args.ns.create(Kind::User)?,
                b'F' => args.ns.create(Kind::Cgroup)?,
                b'h' => {
                    let name = text(&opt)?;
                    if name.is_empty() || name.len() > 64 {
                        return Err(bad("invalid hostname"));
                    }
                    once(&mut args.hostname, name.into())?;
                    args.ns.create(Kind::Uts)?;
                }
                b'j' => args.ns.join(text(&opt)?)?,
                b'c' => args.no_new_privs = true,
                b'i' => args.immediate = true,
                b'y' => args.console = true,
                b'E' => (), // No less isolated retry is available, even without -E.
                _ => return Err(bad(format!("unknown option -{}", char::from(ch)))),
            }
        }
    }
    args.argv.extend(it);
    if args.bundle.is_none() {
        args.ns.slim_defaults()?;
        if args.argv.is_empty() || (args.ns.empty() && args.caps.is_none() && args.filter.is_none())
        {
            return Err(bad(HELP));
        }
    } else if !args.argv.is_empty() {
        return Err(bad("OCI supplies process.args"));
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cmd(s: &str) -> Result<Args> {
        parse(s.split_whitespace().map(OsString::from))
    }
    #[test]
    fn procd_and_opaque_arguments() {
        let a = cmd("-t 4 -n dnsmasq -clpsoD -r /tmp/a:/dest -w/tmp/b -- /bin/tool -r --").unwrap();
        assert_eq!(a.timeout, Duration::from_secs(4));
        assert_eq!(a.binds[2].target, Path::new("/dest"));
        assert!(!a.binds[3].readonly);
        assert!(a.no_new_privs && a.procfs && a.sysfs && a.readonly);
        assert_eq!(a.argv, ["/bin/tool", "-r", "--"]);
        assert_eq!(cmd("-Cfoo /bin/tool -p").unwrap().argv, ["/bin/tool", "-p"]);
        let a = parse([
            "-p".into(),
            "/foo".into(),
            OsStr::from_bytes(&[255]).to_owned(),
        ])
        .unwrap();
        assert_eq!(a.argv[1].as_bytes(), [255]);
    }
    #[test]
    fn no_implicit_unconfined_execution() {
        for s in [
            "",
            "-c -- /bin/true",
            "-p",
            "-Zp /bin/true",
            "-p -r",
            "-p -w /x:../y /bin/true",
            "-S x -S y /bin/true",
            "-p -t -1 /bin/true",
            "-T 4m,rw /bin/true",
            "-p -n ../name /bin/true",
            "-p -j 1:mnt /bin/true",
            "-p -J /bundle /override",
        ] {
            assert!(cmd(s).is_err(), "{s}");
        }
    }
}
