//! Metadata is an external protocol: matching by executable
//! basename is insufficient. Both rpcd modules scan text in /etc/init.d,
//! and procd runs the same file via /etc/rc.d. The kernel selects our
//! interpreter; these records have no shell body or evaluated user input.

use std::fmt::Write as _;

pub const PROGRAM: &str = "/usr/libexec/owrt-init";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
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
    Led,
    Track,
    Steering,
    Ntp,
}

#[derive(Clone, Copy)]
pub struct Spec {
    pub unit: Unit,
    pub name: &'static str,
    pub start: u8,
    pub stop: Option<u8>,
}

impl Spec {
    const fn new(unit: Unit, name: &'static str, start: u8, stop: Option<u8>) -> Self {
        Self {
            unit,
            name,
            start,
            stop,
        }
    }

    pub fn path(self) -> String {
        format!("/etc/init.d/{}", self.name)
    }

    pub fn descriptor(self) -> String {
        let mut record = format!("#!{PROGRAM}\nSTART={:02}\n", self.start);
        if let Some(stop) = self.stop {
            let _ = writeln!(record, "STOP={stop:02}");
        }
        if self.unit != Unit::Led {
            record.push_str("USE_PROCD=1\n");
        }
        record
    }

    pub fn links(self) -> impl Iterator<Item = String> {
        std::iter::once(format!("S{:02}{}", self.start, self.name))
            .chain(self.stop.map(|n| format!("K{n:02}{}", self.name)))
    }
}

pub const UNITS: &[Spec] = &[
    Spec::new(Unit::Urngd, "urngd", 0, None),
    Spec::new(Unit::System, "system", 10, None),
    Spec::new(Unit::Log, "log", 12, Some(89)),
    Spec::new(Unit::Steering, "packet_steering", 25, None),
    Spec::new(Unit::Track, "ucitrack", 80, None),
    Spec::new(Unit::Gpio, "gpio_switch", 94, Some(10)),
    Spec::new(Unit::Led, "led", 96, None),
    Spec::new(Unit::Ntp, "sysntpd", 98, None),
    Spec::new(Unit::Rpcd, "rpcd", 12, None),
    Spec::new(Unit::Wpad, "wpad", 19, Some(21)),
    Spec::new(Unit::Radius, "radius", 30, None),
    Spec::new(Unit::Odhcpd, "odhcpd", 35, Some(85)),
    Spec::new(Unit::Cron, "cron", 50, None),
    Spec::new(Unit::Seed, "urandom_seed", 99, None),
    Spec::new(Unit::UbiHealth, "ubihealthd", 99, None),
];
