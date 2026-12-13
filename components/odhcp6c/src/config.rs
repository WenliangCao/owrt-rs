//! OpenWrt command-line and runtime configuration. Parsing never mutates
//! a running transaction; ubus edits a candidate and commits it as a unit.
use crate::wire::{Iaid, MAX_STATE, Options, Prefix, pack_name, put, unhex};
use std::net::Ipv6Addr;
use std::num::NonZeroU8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Mode {
    None,
    Try,
    Force,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum InterfaceId {
    LinkLocal,
    Eui64,
    Random,
    Fixed([u8; 8]),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Authentication {
    None,
    Token,
    ReconfigureKey,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PrefixHint {
    pub id: Iaid,
    pub network: Prefix,
}

/// The seven externally configurable retry profiles, in ubus policy order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Exchange {
    Solicit,
    Request,
    Renew,
    Rebind,
    Release,
    Decline,
    Info,
}
impl Exchange {
    pub fn number(self) -> u8 {
        match self {
            Self::Solicit => 1,
            Self::Request => 3,
            Self::Renew => 5,
            Self::Rebind => 6,
            Self::Release => 8,
            Self::Decline => 9,
            Self::Info => 11,
        }
    }
    pub const POLICIES: [(&'static str, Self); 7] = [
        ("msg_solicit", Self::Solicit),
        ("msg_request", Self::Request),
        ("msg_renew", Self::Renew),
        ("msg_rebind", Self::Rebind),
        ("msg_release", Self::Release),
        ("msg_decline", Self::Decline),
        ("msg_inforeq", Self::Info),
    ];
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Retry {
    pub delay: u8,
    pub initial: NonZeroU8,
    pub maximum: u32,
    pub attempts: u8,
}
impl Retry {
    const fn new(delay: u8, initial: u8, maximum: u32, attempts: u8) -> Self {
        Self {
            delay,
            initial: NonZeroU8::new(initial).expect("positive initial timeout"),
            maximum,
            attempts,
        }
    }
}
/// Contains a potentially secret token: intentionally not Debug.
#[derive(Clone)]
pub(crate) struct Dhcp {
    pub na: Mode,
    pub pd: Mode,
    pub hints: Vec<PrefixHint>,
    pub stateful_only: bool,
    pub strict_7550: bool,
    pub slaac: bool,
    pub release: bool,
    pub fqdn: bool,
    pub accept_reconfigure: bool,
    pub ignore_unicast: bool,
    pub strict_oro: bool,
    pub client_id: Option<Vec<u8>>,
    pub requested: Vec<u16>,
    pub sent: Vec<u8>,
    pub class: u8,
    pub priority: u8,
    pub irt_default: u32,
    pub irt_min: u32,
    pub random_factor: u16,
    pub auth: Authentication,
    pub token: Option<String>,
    pub retry: [Retry; 7],
}
impl Default for Dhcp {
    fn default() -> Self {
        Self {
            na: Mode::Try,
            pd: Mode::None,
            hints: Vec::new(),
            stateful_only: false,
            strict_7550: false,
            slaac: true,
            release: true,
            fqdn: true,
            accept_reconfigure: true,
            ignore_unicast: false,
            strict_oro: false,
            client_id: None,
            requested: Vec::new(),
            sent: Vec::new(),
            class: 0,
            priority: 0,
            irt_default: 86400,
            irt_min: 600,
            random_factor: 100,
            auth: Authentication::ReconfigureKey,
            token: None,
            retry: [
                Retry::new(1, 1, 120, 0),
                Retry::new(0, 1, 30, 10),
                Retry::new(0, 10, 600, 0),
                Retry::new(0, 10, 600, 0),
                Retry::new(0, 1, 0, 4),
                Retry::new(0, 1, 0, 4),
                Retry::new(1, 1, 3600, 0),
            ],
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RaPolicy {
    pub iid: InterfaceId,
    pub holdoff: u32,
    pub limit_dns: bool,
}
impl Default for RaPolicy {
    fn default() -> Self {
        Self {
            iid: InterfaceId::LinkLocal,
            holdoff: 3,
            limit_dns: true,
        }
    }
}

pub(crate) struct Config {
    pub device: String,
    pub dhcp: Dhcp,
    pub ra: RaPolicy,
    pub script: Option<String>,
    pub daemon: bool,
    pub pidfile: Option<String>,
    pub level: u8,
}

#[derive(Clone, Copy)]
enum Encoding {
    Hex,
    Text,
    Domain,
    IpList,
    Classes,
}
const SEND_OPTIONS: [(&str, u16, Encoding); 11] = [
    ("authentication", 11, Encoding::Hex),
    ("userclass", 15, Encoding::Classes),
    ("vendorclass", 16, Encoding::Hex),
    ("sipserver_d", 21, Encoding::Domain),
    ("sipserver_a", 22, Encoding::IpList),
    ("dns", 23, Encoding::IpList),
    ("search", 24, Encoding::Domain),
    ("sntpservers", 31, Encoding::IpList),
    ("ntpserver", 56, Encoding::Hex),
    ("vss", 68, Encoding::Hex),
    ("mud_url_v6", 112, Encoding::Text),
];
/// The pinned image recognizes these internally. Unrecognized options are
/// intentionally accepted as user-supplied data, including Captive Portal 103.
pub(crate) fn internal(code: u16) -> bool {
    matches!(code,1..=9|12..=14|18..=20|25..=26|32|37..=39|43..=48|53|61|64|66..=67|79..=83|87|89..=96|100..=102|105..=110|114..=135)
}
pub(crate) fn requested(code: u16, msg: Exchange) -> bool {
    match code {
        82 => msg == Exchange::Solicit,
        32 | 83 => msg == Exchange::Info,
        67 => msg != Exchange::Info,
        21..=24 | 31 | 39 | 56 | 64 | 94..=96 => true,
        11 | 15 | 16 | 68 | 112 => false,
        _ => !internal(code),
    }
}
pub(crate) fn passthru(code: u16) -> bool {
    matches!(code, 6 | 8 | 9 | 14 | 18 | 19 | 26 | 67)
        || (!internal(code) && !matches!(code, 11 | 112))
}

fn code_number(name: &str) -> Option<u16> {
    if let Some(hex) = name.strip_prefix("0x").or_else(|| name.strip_prefix("0X")) {
        u16::from_str_radix(hex, 16).ok()
    } else if name.starts_with('0') {
        u16::from_str_radix(name, 8).ok()
    } else {
        name.parse().ok()
    }
}
impl Dhcp {
    pub fn addresses(&mut self, mode: &str) -> Option<()> {
        self.na = match mode {
            "try" => Mode::Try,
            "none" => Mode::None,
            "force" => {
                self.slaac = false;
                Mode::Force
            }
            _ => return None,
        };
        Some(())
    }
    pub fn add_request(&mut self, code: u16) -> Option<()> {
        if self.requested.len() >= MAX_STATE / 2 {
            return None;
        }
        self.requested.push(code);
        Some(())
    }
    fn hint(&mut self, value: &str, automatic: &mut u32) -> Option<()> {
        // C request = 32-bit IAID + length + padding + in6_addr.
        if self.hints.len() >= MAX_STATE / 24 {
            return None;
        }
        let (addr, value) = match value.split_once('/') {
            Some((address, right)) => (address.parse().ok()?, right),
            None => (Ipv6Addr::UNSPECIFIED, value),
        };
        let end = value.find([',', ':']).unwrap_or(value.len());
        let length = value[..end].parse().ok()?;
        let network = Prefix::new(addr, length)?;
        let id = match value.as_bytes().get(end) {
            Some(b':') => u32::from_str_radix(&value[end + 1..], 16).ok()?,
            Some(b',') if value.len() > end + 1 => {
                let mut id = [0; 4];
                let rest = &value.as_bytes()[end + 1..];
                let n = rest.len().min(4);
                id[..n].copy_from_slice(&rest[..n]);
                u32::from_be_bytes(id)
            }
            _ => {
                *automatic += 1;
                *automatic
            }
        };
        if self.pd == Mode::None {
            self.pd = Mode::Try
        }
        self.hints.push(PrefixHint {
            id: Iaid(id),
            network,
        });
        Some(())
    }
    pub fn option(&mut self, option: &str) -> Option<()> {
        let (name, mut value) = option.split_once(':')?;
        if name.is_empty() || value.is_empty() || value.len() > 3 * MAX_STATE {
            return None;
        }
        let number = code_number(name);
        let (code, kind) = if let Some(&(_, code, kind)) = SEND_OPTIONS
            .iter()
            .find(|(n, c, _)| *n == name || Some(*c) == number)
        {
            (code, kind)
        } else {
            let code = number?;
            if internal(code) {
                return None;
            }
            if let Some(first @ ('\'' | '"')) = value.chars().next()
                && value.ends_with(first)
                && value.len() >= 2
            {
                value = &value[1..value.len() - 1];
                (code, Encoding::Text)
            } else {
                (code, Encoding::Hex)
            }
        };
        if Options::parse(&self.sent)?.first(code).is_some() {
            return None;
        }
        let split = [' ', ',', '\t'];
        let payload = match kind {
            Encoding::Hex => unhex(value, MAX_STATE)?,
            Encoding::Text if !value.contains(split) => value.as_bytes().to_vec(),
            Encoding::Domain if !value.contains(split) => pack_name(value)?,
            Encoding::Classes | Encoding::IpList => {
                let mut bytes = Vec::new();
                for word in value.split(split) {
                    if matches!(kind, Encoding::Classes) {
                        bytes.extend_from_slice(&u16::try_from(word.len()).ok()?.to_be_bytes());
                        bytes.extend_from_slice(word.as_bytes());
                    } else {
                        bytes.extend_from_slice(&word.parse::<Ipv6Addr>().ok()?.octets())
                    }
                    if bytes.len() > MAX_STATE {
                        return None;
                    }
                }
                bytes
            }
            _ => return None,
        };
        if payload.is_empty() || self.sent.len() + payload.len() + 4 > MAX_STATE {
            return None;
        }
        put(&mut self.sent, code, &payload);
        Some(())
    }
}
impl Config {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Option<Self> {
        let mut cfg = Self {
            device: String::new(),
            dhcp: Dhcp::default(),
            ra: RaPolicy::default(),
            script: Some("/lib/netifd/dhcpv6.script".into()),
            daemon: false,
            pidfile: None,
            level: 4,
        };
        let d = &mut cfg.dhcp;
        let mut args = args.into_iter();
        let mut automatic = 0;
        while let Some(arg) = args.next() {
            if arg == "--" {
                cfg.device = args.next()?;
                break;
            }
            if arg == "--strict-rfc7550" {
                d.strict_7550 = true;
                continue;
            }
            if !arg.starts_with('-') || arg == "-" {
                cfg.device = arg;
                break;
            }
            let mut letters = arg[1..].chars();
            while let Some(key) = letters.next() {
                match key {
                    'S' => d.slaac = false,
                    'D' => d.stateful_only = true,
                    'F' => {
                        d.slaac = false;
                        d.pd = Mode::Force
                    }
                    'R' => d.strict_oro = true,
                    'U' => d.ignore_unicast = true,
                    'E' => cfg.script = None,
                    'k' => d.release = false,
                    'L' => cfg.ra.limit_dns = false,
                    'e' => (),
                    'd' => cfg.daemon = true,
                    'f' => d.fqdn = false,
                    'a' => d.accept_reconfigure = false,
                    'v' => eprintln!("The -v flag is deprecated and will be removed. Use -l[0-7]."),
                    'N' | 'V' | 'P' | 'c' | 'i' | 'r' | 'u' | 'x' | 's' | 'K' | 't' | 'C' | 'm'
                    | 'p' | 'l' => {
                        let value = if letters.as_str().is_empty() {
                            args.next()?
                        } else {
                            letters.as_str().to_owned()
                        };
                        match key {
                            'N' => d.addresses(&value)?,
                            'P' => d.hint(&value, &mut automatic)?,
                            'V' => d.option(&format!("vendorclass:{value}"))?,
                            'u' => d.option(&format!("userclass:{value}"))?,
                            'x' => d.option(&value)?,
                            'c' => {
                                if d.client_id.is_some() {
                                    return None;
                                }
                                d.client_id = Some(unhex(&value, 130)?)
                            }
                            'i' => {
                                cfg.ra.iid = match value.as_str() {
                                    "eui64" => InterfaceId::Eui64,
                                    "random" => InterfaceId::Random,
                                    _ => match value.parse::<Ipv6Addr>() {
                                        Ok(ip) => {
                                            InterfaceId::Fixed(ip.octets()[8..].try_into().ok()?)
                                        }
                                        Err(_) => {
                                            eprintln!("Invalid interface-ID: {value}");
                                            cfg.ra.iid
                                        }
                                    },
                                }
                            }
                            'r' => {
                                for code in value.split(',') {
                                    d.add_request(code.parse().ok()?)?
                                }
                            }
                            's' => {
                                if cfg.script.is_some() {
                                    cfg.script = Some(value)
                                }
                            }
                            'p' => cfg.pidfile = Some(value),
                            'K' => {
                                if let Some(n) = value.parse().ok().filter(|n| *n <= 6) {
                                    d.priority = n
                                } else {
                                    eprintln!("Invalid SK priority value")
                                }
                            }
                            'C' => {
                                if let Some(n) = value.parse().ok().filter(|n| *n <= 63) {
                                    d.class = n
                                } else {
                                    eprintln!("Invalid DSCP value")
                                }
                            }
                            't' => {
                                if let Ok(max) = value.parse::<u16>() {
                                    d.retry[Exchange::Solicit as usize].maximum = max.into()
                                } else {
                                    eprintln!("Invalid retransmission Maximum Timeout value")
                                }
                            }
                            'm' => cfg.ra.holdoff = value.parse().ok()?,
                            'l' => cfg.level = (value.parse::<i32>().unwrap_or_default() & 7) as u8,
                            _ => unreachable!(),
                        }
                        break;
                    }
                    _ => return None,
                }
            }
        }
        let ifname = cfg.device.as_str();
        (!ifname.is_empty()
            && ifname.len() < 16
            && !matches!(ifname, "." | "..")
            && !ifname.contains(['/', ':', '\0'])
            && !ifname.contains(char::is_whitespace))
        .then_some(cfg)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn parse(options: &str) -> Option<Config> {
        Config::parse(options.split_whitespace().map(str::to_owned))
    }
    #[test]
    fn netifd_cli() {
        let c=parse("-s /lib/netifd/dhcpv6.script -Ntry -P2001:db8:3400::/56:abcdef -P0 -P48:1 -P64,wan6 -c00030001001122334455 -RUk -r64 -r94,95,96 -x15:office -t120 -m60 --strict-rfc7550 eth0.2").unwrap();
        assert_eq!(c.device, "eth0.2");
        assert_eq!(c.ra.holdoff, 60);
        let d = c.dhcp;
        assert!(d.ignore_unicast && d.strict_7550 && !d.release);
        assert_eq!(
            d.hints.iter().map(|h| h.id.0).collect::<Vec<_>>(),
            [0xABCDEF, 1, 1, 0x77616e36]
        );
        assert_eq!(d.requested, [64, 94, 95, 96]);
        assert_eq!(d.sent, b"\0\x0f\0\x08\0\x06office");
        assert_eq!(d.client_id.unwrap(), [0, 3, 0, 1, 0, 17, 34, 51, 68, 85]);
    }
    #[test]
    fn hook_override_and_modes() {
        assert_eq!(parse("-E -s /custom -Nnone ppp").unwrap().script, None);
        assert!(!parse("-F -Nnone ppp").unwrap().dhcp.slaac);
        assert_eq!(
            parse("-s /custom wan").unwrap().script.as_deref(),
            Some("/custom")
        );
        for bad in [
            "-P129 wan",
            "-P400 wan",
            "-x1:ab wan",
            "-r65536 wan",
            "-ufoo -ufoo wan",
            "-i",
            "-x0x200:aa -x512:bb wan",
            "../x",
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn send_options() {
        let mut d = Dhcp::default();
        for opt in [
            "vendorclass:aabb",
            "dns:2001:db8::1,2001:db8::2",
            "search:example.org",
            "0x202:'ABC'",
        ] {
            d.option(opt).unwrap();
        }
        let options = Options::parse(&d.sent).unwrap();
        assert_eq!(options.first(16), Some([0xaa, 0xbb].as_slice()));
        assert_eq!(options.first(23).unwrap().len(), 32);
        assert_eq!(options.first(24).unwrap(), b"\x07example\x03org\x00");
        assert_eq!(options.first(514).unwrap(), b"ABC");
    }
}
