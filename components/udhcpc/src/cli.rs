//! OpenWrt 25.12.6 BusyBox profile (MMU, long options, no custom port/ARP probe).
use super::options::{self, Fields};
use std::ffi::OsString;
use std::net::Ipv4Addr;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

pub(super) const HELP: &str = "\
Usage: udhcpc [-fbqRBvS] [-t N] [-T SEC] [-A SEC|-n]
\t[-i IFACE] [-s PROG] [-p PIDFILE]
\t[-oC] [-r IP] [-V VENDOR] [-F NAME] [-x OPT:VAL]... [-O OPT]...

-i IFACE  Network interface (required on this image)
-s PROG   DHCP callback (default /usr/share/udhcpc/default.script)
-p FILE   Write pid file
-f        Foreground
-b        Background on failure (overrides -n)
-n        Exit on failure
-q        Quit after first lease
-R        Release when quitting
-S        Also log to syslog
-v        Accepted for compatibility (image debug level 0)
-B        Ask for broadcast replies
-t N      Discover attempts (default 3, 0 unlimited)
-T SEC    Interval between attempts (default 3)
-A SEC    Restart delay after failure (default 20)
-r IP     Request this address
-o        No default option requests
-O OPT    Request additional named or numeric option
-x K:V    Send named option, or numeric code with hex or quoted value
-F NAME   Request DNS update for this name
-V STR    Vendor string (default udhcp 1.37.0, empty suppresses)
-C        Suppress the default hardware client ID

Signals: USR1 renew, USR2 release, TERM quit";

const LONG: &[(&str, u8)] = &[
    ("clientid-none", b'C'),
    ("vendorclass", b'V'),
    ("fqdn", b'F'),
    ("interface", b'i'),
    ("now", b'n'),
    ("pidfile", b'p'),
    ("quit", b'q'),
    ("release", b'R'),
    ("request", b'r'),
    ("script", b's'),
    ("timeout", b'T'),
    ("retries", b't'),
    ("tryagain", b'A'),
    ("syslog", b'S'),
    ("request-option", b'O'),
    ("no-default-options", b'o'),
    ("foreground", b'f'),
    ("background", b'b'),
    ("broadcast", b'B'),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Failure {
    Retry,
    Quit,
    Detach,
}

pub(super) struct Config {
    pub interface: String,
    pub script: PathBuf,
    pub pidfile: Option<PathBuf>,
    pub foreground: bool,
    pub failure: Failure,
    pub quit: bool,
    pub release: bool,
    pub syslog: bool,
    pub broadcast: bool,
    pub requested: Option<Ipv4Addr>,
    pub tries: u32,
    pub interval: u32,
    pub pause: u32,
    pub parameters: Vec<u8>,
    pub fields: Fields,
    /// Position of the automatically generated client-id. Only this one
    /// tracks link MAC changes. User-provided IDs remain opaque.
    pub hardware_id: Option<usize>,
}

fn decimal(bytes: &[u8]) -> Result<u32, String> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|n| *n <= i32::MAX as u32)
        .ok_or_else(|| "invalid timeout or retry count".into())
}

impl Config {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut cfg = Config {
            interface: String::new(),
            script: "/usr/share/udhcpc/default.script".into(),
            pidfile: None,
            foreground: false,
            failure: Failure::Retry,
            quit: false,
            release: false,
            syslog: false,
            broadcast: false,
            requested: None,
            tries: 3,
            interval: 3,
            pause: 20,
            parameters: Vec::new(),
            fields: Vec::new(),
            hardware_id: None,
        };
        let mut defaults = true;
        let mut client_id = true;
        let mut vendor = b"udhcp 1.37.0".to_vec();
        let mut fqdn = None;
        let mut request = [false; 255];
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let raw = arg.as_encoded_bytes();
            if raw == b"--" {
                break;
            }
            if !raw.starts_with(b"-") || raw.len() == 1 {
                continue;
            }
            let mut short = &raw[1..];
            let mut explicit = None;
            let single;
            if let Some(long) = short.strip_prefix(b"-") {
                let mut split = long.splitn(2, |&b| b == b'=');
                let name = split.next().unwrap_or_default();
                let mut matches = LONG.iter().filter(|(k, _)| k.as_bytes().starts_with(name));
                let Some(&(found, code)) = matches.next() else {
                    return Err("unrecognized option".into());
                };
                if name != found.as_bytes() && matches.next().is_some() {
                    return Err("ambiguous option".into());
                }
                single = [code];
                short = &single;
                explicit = split.next();
            }
            while let Some((&flag, tail)) = short.split_first() {
                short = tail;
                let next;
                let value = if b"VFiprsTtAOx".contains(&flag) {
                    if let Some(val) = explicit.take() {
                        val
                    } else if short.is_empty() {
                        next = args.next().ok_or("missing option argument")?.into_vec();
                        &next
                    } else {
                        std::mem::take(&mut short)
                    }
                } else {
                    if explicit.is_some() {
                        return Err("unexpected option argument".into());
                    }
                    &[][..]
                };
                match flag {
                    b'f' => cfg.foreground = true,
                    b'b' => cfg.failure = Failure::Detach,
                    b'n' => {
                        if cfg.failure != Failure::Detach {
                            cfg.failure = Failure::Quit;
                        }
                    }
                    b'R' => cfg.release = true,
                    b'q' => cfg.quit = true,
                    b'S' => cfg.syslog = true,
                    b'v' => (),
                    b'B' => cfg.broadcast = true,
                    b'o' => defaults = false,
                    b'C' => client_id = false,
                    b'i' => {
                        cfg.interface = std::str::from_utf8(value)
                            .map_err(|_| "invalid interface name")?
                            .into()
                    }
                    b's' => cfg.script = OsString::from_vec(value.to_vec()).into(),
                    b'p' => cfg.pidfile = Some(OsString::from_vec(value.to_vec()).into()),
                    b'r' => {
                        cfg.requested = Some(options::address(value).ok_or("invalid requested IP")?)
                            .filter(|ip| !ip.is_unspecified())
                    }
                    b'T' => cfg.interval = decimal(value)?,
                    b't' => cfg.tries = decimal(value)?,
                    b'A' => cfg.pause = decimal(value)?,
                    b'O' => request[options::by_name(value)?.code as usize] = true,
                    b'x' => options::insert(&mut cfg.fields, value)?,
                    b'V' => vendor = value[..value.len().min(254)].to_vec(),
                    b'F' => {
                        if value.len() > 252 {
                            return Err("FQDN too long".into());
                        }
                        let mut data = vec![1, 0, 0];
                        data.extend_from_slice(value);
                        fqdn = Some(data);
                    }
                    _ => return Err(format!("invalid option: -{}", char::from(flag))),
                }
            }
        }
        if cfg.interface.is_empty() || cfg.interface.len() >= 16 {
            return Err("invalid or missing interface".into());
        }
        if defaults {
            for i in [1, 3, 6, 12, 15, 28, 42] {
                request[i] = true;
            }
        }
        cfg.parameters = (1..=254u8).filter(|n| request[*n as usize]).collect();
        if let Some(data) = fqdn {
            // -F is inserted before -x is interpreted, so a numeric scalar
            // specified subsequently cannot override the named FQDN.
            let i = cfg.fields.partition_point(|(n, _)| *n < 81);
            if cfg.fields.get(i).is_some_and(|v| v.0 == 81) {
                cfg.fields[i].1 = data;
            } else {
                cfg.fields.insert(i, (81, data));
            }
        }
        if !vendor.is_empty() {
            let i = cfg.fields.partition_point(|(n, _)| *n < 60);
            cfg.fields.insert(i, (60, vendor));
        }
        if client_id && !cfg.fields.iter().any(|entry| entry.0 == 61) {
            let i = cfg.fields.partition_point(|(n, _)| *n < 61);
            cfg.fields.insert(i, (61, vec![1, 0, 0, 0, 0, 0, 0]));
            cfg.hardware_id = Some(i);
        }
        super::wire::check_size(&cfg)?;
        Ok(cfg)
    }

    pub fn set_mac(&mut self, mac: [u8; 6]) {
        if let Some(i) = self.hardware_id {
            self.fields[i].1[1..].copy_from_slice(&mac);
        }
    }
}
