//! Metadata is an external protocol: matching by executable
//! basename is insufficient. Both rpcd modules scan text in /etc/init.d,
//! and procd runs the same file via /etc/rc.d. The kernel selects our
//! interpreter; these records have no shell body or evaluated user input.

use std::fmt::Write as _;

pub const PROGRAM: &str = "/usr/libexec/owrt-init";

pub const HOTPLUG: &str = "/sbin/hotplug-call";
pub const WIFI_DETECT: &str = "/etc/hotplug.d/ieee80211/10-wifi-detect";
pub const NET_SYSCTL: &str = "/etc/hotplug.d/net/00-sysctl";
pub const FIREWALL_NOTICE: &str = "/etc/hotplug.d/iface/20-firewall";
pub const LED_NOTICE: &str = "/etc/hotplug.d/leds/00-init";
pub const DNSSEC_NOTICE: &str = "/etc/hotplug.d/ntp/25-dnsmasqsec";
pub const NETSTATE: &str = "/etc/hotplug.d/iface/00-netstate";

pub const HOTPLUG_HANDLERS: &[&str] = &[
    NETSTATE,
    WIFI_DETECT,
    NET_SYSCTL,
    FIREWALL_NOTICE,
    LED_NOTICE,
    DNSSEC_NOTICE,
];

pub const HOTPLUG_SWITCH: &str = "--owrt-hotplug-handler";

pub fn hotplug_descriptor(path: &str) -> String {
    format!("#!/bin/sh\nexec {PROGRAM} {HOTPLUG_SWITCH} {path}\n")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Dropbear,
    Network,
    Firewall,
    Rpcd,
    Odhcpd,
    Urngd,
    Seed,
    Radius,
    UbiHealth,
    Cron,
    Wpad,
    System,
    Log,
    Gpio,
    Once(Operation),
    Track,
    Steering,
    Ntp,
    Httpd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Led,
    Sysctl,
    Sysfixtime,
    Umount,
}

// Stop-only scripts have no start link. In particular, 00 is a real
// priority, not a sentinel for "not started".
#[derive(Clone, Copy)]
enum Schedule {
    Start(u8, Option<u8>),
    Shutdown(u8),
}

#[derive(Clone, Copy)]
pub struct Spec {
    pub unit: Unit,
    pub name: &'static str,
    schedule: Schedule,
}

impl Spec {
    const fn new(unit: Unit, name: &'static str, start: u8, stop: Option<u8>) -> Self {
        Self {
            unit,
            name,
            schedule: Schedule::Start(start, stop),
        }
    }

    pub fn path(self) -> String {
        format!("/etc/init.d/{}", self.name)
    }

    fn priorities(self) -> (Option<u8>, Option<u8>) {
        match self.schedule {
            Schedule::Start(n, stop) => (Some(n), stop),
            Schedule::Shutdown(n) => (None, Some(n)),
        }
    }

    pub fn descriptor(self) -> String {
        let (start, stop) = self.priorities();
        let mut record = format!("#!{PROGRAM}\n");
        if let Some(n) = start {
            let _ = writeln!(record, "START={n:02}");
        }
        if let Some(n) = stop {
            let _ = writeln!(record, "STOP={n:02}");
        }
        if !matches!(self.unit, Unit::Once(_)) {
            record.push_str("USE_PROCD=1\n");
        }
        record
    }

    pub fn links(self) -> impl Iterator<Item = String> {
        let (start, stop) = self.priorities();
        start
            .map(|n| format!("S{n:02}{}", self.name))
            .into_iter()
            .chain(stop.map(|n| format!("K{n:02}{}", self.name)))
    }
}

pub const UNITS: &[Spec] = &[
    Spec::new(Unit::Once(Operation::Sysfixtime), "sysfixtime", 0, Some(90)),
    Spec::new(Unit::Urngd, "urngd", 0, None),
    Spec::new(Unit::System, "system", 10, None),
    Spec::new(Unit::Once(Operation::Sysctl), "sysctl", 11, None),
    Spec::new(Unit::Log, "log", 12, Some(89)),
    Spec::new(Unit::Dropbear, "dropbear", 19, Some(50)),
    Spec::new(Unit::Firewall, "firewall", 19, None),
    Spec::new(Unit::Network, "network", 20, Some(90)),
    Spec::new(Unit::Steering, "packet_steering", 25, None),
    Spec::new(Unit::Track, "ucitrack", 80, None),
    Spec::new(Unit::Gpio, "gpio_switch", 94, Some(10)),
    Spec::new(Unit::Once(Operation::Led), "led", 96, None),
    Spec::new(Unit::Ntp, "sysntpd", 98, None),
    Spec::new(Unit::Rpcd, "rpcd", 12, None),
    Spec::new(Unit::Wpad, "wpad", 19, Some(21)),
    Spec::new(Unit::Radius, "radius", 30, None),
    Spec::new(Unit::Odhcpd, "odhcpd", 35, Some(85)),
    Spec::new(Unit::Cron, "cron", 50, None),
    Spec::new(Unit::Httpd, "uhttpd", 50, None),
    Spec::new(Unit::Seed, "urandom_seed", 99, None),
    Spec {
        unit: Unit::Once(Operation::Umount),
        name: "umount",
        schedule: Schedule::Shutdown(90),
    },
    Spec::new(Unit::UbiHealth, "ubihealthd", 99, None),
];
