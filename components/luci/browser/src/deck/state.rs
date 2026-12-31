//! Router history and live samples. Rates come from byte counters and the router's own clock, never
//! from the arrival time of a reply. Nothing here touches the DOM.

use super::kind::Kind;
use crate::json::Json;
use std::collections::{BTreeMap, VecDeque};

/// Ten minutes per device, and fourteen minutes on the overview.
const KEEP: usize = 200;
pub(super) const WAN_WINDOW: f64 = 840.;
const WAN_SAMPLES: usize = 841; // At most one accepted router sample per second.
/// Seconds after which two counters no longer describe the current rate.
pub(super) const GAP: f64 = 30.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub at: f64,
    pub down: f64,
    pub up: f64,
}

#[derive(Clone, Default)]
pub struct Series(VecDeque<Point>);

impl Series {
    fn push(&mut self, point: Point) {
        self.push_bounded(point, KEEP);
    }
    fn push_bounded(&mut self, point: Point, keep: usize) {
        if self.0.len() == keep {
            self.0.pop_front();
        }
        self.0.push_back(point);
    }
    pub fn points(&self) -> impl DoubleEndedIterator<Item = &Point> + ExactSizeIterator {
        self.0.iter()
    }
    pub fn last(&self) -> Point {
        self.0.back().copied().unwrap_or_default()
    }
}

pub fn number(value: Option<&Json>) -> Option<f64> {
    match value? {
        Json::Int(n) => Some(*n as f64),
        Json::Float(n) if n.is_finite() => Some(*n),
        _ => None,
    }
}

pub fn num(value: &Json, key: &str) -> Option<f64> {
    number(value.get(key))
}

pub fn text<'a>(value: &'a Json, key: &str) -> &'a str {
    value.get(key).and_then(Json::as_str).unwrap_or_default()
}

pub fn list<'a>(value: &'a Json, key: &str) -> &'a [Json] {
    value.get(key).and_then(Json::as_array).unwrap_or_default()
}

pub fn strings<'a>(value: &'a Json, key: &str) -> Vec<&'a str> {
    list(value, key).iter().filter_map(Json::as_str).collect()
}

pub fn members<'a>(value: &'a Json, key: &str) -> &'a [(String, Json)] {
    match value.get(key) {
        Some(Json::Object(items)) => items,
        _ => &[],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Band {
    Wired,
    Two,
    Five,
    Six,
    Unknown,
}

impl Band {
    pub fn name(self) -> &'static str {
        match self {
            Self::Wired => "LAN",
            Self::Two => "2.4G",
            Self::Five => "5G",
            Self::Six => "6G",
            Self::Unknown => "Wi-Fi",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Radio {
    pub dev: String,
    pub ssid: String,
    pub band: Band,
    pub up: bool,
    pub channel: Option<i64>,
    pub frequency: Option<i64>,
    pub width: u32,
    pub mode: String,
    pub power: Option<i64>,
    pub noise: Option<i64>,
    pub chip: String,
}

/// `HE80` is an 80 MHz Wi-Fi 6 channel.
fn width(htmode: &str) -> u32 {
    let digits: String = htmode
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().unwrap_or(20)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counters {
    pub bytes: Option<f64>,
    pub errors: Option<f64>,
    pub dropped: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Port {
    pub name: String,
    pub networks: Vec<String>,
    pub carrier: Option<bool>,
    pub speed: Option<i64>,
    pub full_duplex: Option<bool>,
    pub counters: Counters,
}

impl Port {
    pub fn up(&self) -> bool {
        self.carrier == Some(true)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Presence {
    Online,
    /// Leased, but no link evidence was readable either way.
    Leased,
    Offline,
}

#[derive(Clone, Debug)]
pub struct Client {
    pub mac: String,
    pub name: String,
    pub kind: Kind,
    pub ip: String,
    pub ip6: Vec<String>,
    pub presence: Presence,
    pub band: Band,
    pub ssid: String,
    /// Radio interface or physical port.
    pub via: String,
    pub signal: Option<i64>,
    pub noise: Option<i64>,
    pub since: Option<i64>,
    pub link: Option<(f64, f64)>,
    pub mode: String,
    pub streams: Option<i64>,
    pub width: Option<i64>,
    pub fixed: bool,
    pub lease: Option<i64>,
    /// From the client's side: what it received and what it sent.
    pub rate: Option<Point>,
    pub total: Option<(f64, f64)>,
}

impl Client {
    pub fn online(&self) -> bool {
        self.presence == Presence::Online
    }
    pub fn wireless(&self) -> bool {
        self.band != Band::Wired
    }
    pub fn title<'a>(&'a self, unknown: &'a str) -> &'a str {
        if self.name.is_empty() {
            unknown
        } else {
            &self.name
        }
    }
    /// Phones and laptops invent an address per network; it names no maker.
    pub fn private_mac(&self) -> bool {
        matches!(self.mac.as_bytes().get(1), Some(b'2' | b'6' | b'a' | b'e'))
    }
}

#[derive(Clone, Copy)]
struct Reading {
    at: f64,
    down: f64,
    up: f64,
    hardware: bool,
}

/// The local clock is for labels. Only monotonic router time measures rates.
fn measured_at(data: &Json) -> Option<f64> {
    num(data, "at")
        .map(|ms| ms / 1000.)
        .or_else(|| num(data, "uptime"))
}

pub fn physical_device(row: &Json) -> &str {
    match text(row, "base") {
        "" => text(row, "dev"),
        name => name,
    }
}

#[derive(Default)]
pub struct Board {
    live: Json2,
    base: Json2,
    series: BTreeMap<String, Series>,
    counters: BTreeMap<String, Reading>,
    ticks: Vec<(f64, f64)>,
    pub usage: super::wan::Usage,
    // A router window has its own clock and daily accounting. Never add
    // overlapping page samples to it.
    router_total: Option<(f64, bool)>,
    pub latency: Vec<(String, Option<f64>)>,
    pub history: Option<Json>,
    pub scans: BTreeMap<String, Json>,
}

/// Json has no Default of its own.
struct Json2(Json);
impl Default for Json2 {
    fn default() -> Self {
        Self(Json::Null)
    }
}

impl Board {
    pub fn live(&self) -> &Json {
        &self.live.0
    }
    pub fn base(&self) -> &Json {
        &self.base.0
    }
    pub fn series(&self, key: &str) -> Option<&Series> {
        self.series.get(key)
    }
    /// What a client moved, from its own point of view. A wired client is
    /// known only while it has a port to itself, and then has a rate.
    pub fn history(&self, client: &Client) -> Option<Series> {
        if client.band != Band::Wired {
            return self.series(&format!("sta:{}", client.mac)).cloned();
        }
        client.rate?;
        let port = self.series(&format!("dev:{}", client.via))?;
        Some(Series(
            port.points()
                .map(|p| Point {
                    at: p.at,
                    down: p.up,
                    up: p.down,
                })
                .collect(),
        ))
    }
    pub fn rate(&self, key: &str) -> Option<Point> {
        let last = self.series(key)?.last();
        (Some(last.at) == measured_at(self.live()) || key == "wan" && self.router_total.is_some())
            .then_some(last)
    }

    /// Anchor labels to the snapshot's wall clock, including the age of a
    /// background sample. The router-local time field belongs to log replay.
    pub fn chart_time(&self, at: f64) -> Option<f64> {
        let live = self.live();
        let elapsed = measured_at(live)? - at;
        Some(num(live, "unix_ms")? / 1000. - elapsed)
    }

    /// Use the same hydrated series for the physical WAN when its own counter
    /// is the source. A tunnel or an aggregate cannot stand in for a port.
    pub fn port_series_key(&self, device: &str) -> String {
        if self.router_total.is_some()
            && self
                .live()
                .get("wan_history")
                .is_some_and(|w| text(w, "device") == device)
        {
            return "wan".into();
        }
        format!("dev:{device}")
    }

    pub fn traffic_total(&self) -> Option<(f64, bool)> {
        self.router_total.or_else(|| self.usage.total())
    }

    /// Full snapshots cover reloads and resuming hidden tabs. Small polls
    /// overlap to bridge request jitter without appending any sample twice.
    fn restore_wan(&mut self, data: &Json, names: &[String], at: f64, full: bool) -> bool {
        let Some(window) = data.get("wan_history") else {
            return false;
        };
        let (Some(bytes), Some(covered), Some(end)) = (
            num(window, "bytes"),
            num(window, "covered"),
            num(window, "at"),
        ) else {
            return false;
        };
        let device = text(window, "device");
        let source = text(window, "source");
        let row = data
            .get("devices")
            .map(|d| list(d, device))
            .unwrap_or_default();
        let start_ms = end - WAN_WINDOW * 1000.;
        let end = end / 1000.;
        if text(self.base(), "scope") != "wan"
            || names != [device]
            || device.is_empty()
            || !matches!(source, "mac" | "stack")
            || row.get(9).and_then(Json::as_str) != Some(source)
            || !(0.0..=4.).contains(&(at - end))
            || bytes < 0.
            || covered < 0.
        {
            return false;
        }
        let mut points = Vec::new();
        let mut last = f64::NEG_INFINITY;
        for sample in list(window, "points") {
            let Some(values) = sample.as_array() else {
                return false;
            };
            let (Some(ms), Some(down), Some(up)) = (
                number(values.first()),
                number(values.get(1)),
                number(values.get(2)),
            ) else {
                return false;
            };
            let at = ms / 1000.;
            if at <= last || ms < start_ms || at > end || down < 0. || up < 0. {
                return false;
            }
            points.push(Point { at, down, up });
            last = at;
        }
        if last != end {
            return false;
        }
        let series = self.series.entry("wan".into()).or_default();
        // The partial reply also replaces any browser-only readings taken
        // during a short outage. A full reply is always authoritative.
        if full {
            series.0.clear();
        } else if let Some(first) = points.first() {
            while series.0.back().is_some_and(|p| p.at >= first.at) {
                series.0.pop_back();
            }
        }
        while series.0.front().is_some_and(|p| p.at < start_ms / 1000.) {
            series.0.pop_front();
        }
        for point in points {
            series.push_bounded(point, WAN_SAMPLES);
        }
        self.router_total = Some((bytes, covered >= 86_340_000.));
        true
    }

    /// A sum of local switch ports is useful on the overview, but cannot
    /// describe the link between the router and the internet.
    pub fn internet_rate(&self) -> Option<Point> {
        self.rate("wan")
            .filter(|_| text(self.base(), "scope") == "wan")
    }

    fn count(&mut self, key: String, reading: Reading) -> Option<Point> {
        let before = self.counters.insert(key.clone(), reading)?;
        let seconds = reading.at - before.at;
        // Both directions must belong to the same counter set. Never bridge
        // a reset, source change or long pause with a fictitious peak.
        if !(0.5..GAP).contains(&seconds)
            || reading.hardware != before.hardware
            || reading.down < before.down
            || reading.up < before.up
        {
            return None;
        }
        let point = Point {
            at: reading.at,
            down: (reading.down - before.down) * 8. / seconds,
            up: (reading.up - before.up) * 8. / seconds,
        };
        self.series.entry(key).or_default().push(point);
        Some(point)
    }

    pub fn ingest(&mut self, data: Json) {
        let clock = measured_at(&data);
        let at = clock.unwrap_or_default();
        let previous = measured_at(self.live());
        if clock.zip(previous).is_some_and(|(new, old)| new < old) {
            // Reboot. Device counters and log timestamps belong to the old boot.
            *self = Self::default();
        }
        let full = data.get("hosts").is_some();
        let changed = full
            && (data.get("uplink") != self.base().get("uplink")
                || data.get("scope") != self.base().get("scope"));
        if full {
            if changed {
                self.series.remove("wan");
                self.usage.clear();
            }
            self.base = Json2(data.clone());
        }
        let names = strings(self.base(), "uplink")
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut uplink = Point {
            at,
            ..Point::default()
        };
        let mut counted = 0;
        let mut present = std::collections::BTreeSet::new();
        for (name, row) in members(&data, "devices") {
            let Some(row) = row.as_array() else { continue };
            let (Some(rx), Some(tx)) = (number(row.first()), number(row.get(1))) else {
                continue;
            };
            let key = format!("dev:{name}");
            present.insert(key.clone());
            let reading = Reading {
                at,
                down: rx,
                up: tx,
                hardware: row.get(9).and_then(Json::as_str) == Some("mac"),
            };
            if let Some(point) = self.count(key, reading).filter(|_| names.contains(name)) {
                counted += 1;
                uplink.down += point.down;
                uplink.up += point.up;
            }
        }
        let restored = self.restore_wan(&data, &names, at, full);
        if !restored && self.router_total.take().is_some() {
            self.usage.clear();
        }
        if !restored && !changed && counted > 0 && counted == names.len() {
            self.series
                .entry("wan".into())
                .or_default()
                .push_bounded(uplink, WAN_SAMPLES);
            if let Some(start) = previous {
                self.usage.record(start, uplink);
            }
        }
        for row in list(&data, "stations") {
            if let (Some(rx), Some(tx)) = (num(row, "rx"), num(row, "tx")) {
                // The access point sends what the client receives.
                let key = format!("sta:{}", text(row, "mac"));
                present.insert(key.clone());
                self.count(
                    key,
                    Reading {
                        at,
                        down: tx,
                        up: rx,
                        hardware: false,
                    },
                );
            }
        }
        self.counters
            .retain(|key, _| clock.is_some() && present.contains(key));
        self.series.retain(|key, _| {
            if key.starts_with("sta:") || key.starts_with("dev:") {
                present.contains(key)
            } else if let Some(sensor) = key.strip_prefix("temp:") {
                data.get("sensors")
                    .is_some_and(|s| num(s, sensor).is_some())
            } else {
                true
            }
        });
        let ticks: Vec<_> = list(&data, "cores")
            .iter()
            .filter_map(|core| {
                let core = core.as_array()?;
                Some((number(core.first())?, number(core.get(1))?))
            })
            .collect();
        if ticks.len() == self.ticks.len() {
            for (n, ((busy, total), (b, t))) in ticks.iter().zip(&self.ticks).enumerate() {
                if total > t {
                    self.series
                        .entry(format!("core:{n}"))
                        .or_default()
                        .push(Point {
                            at,
                            down: ((busy - b) / (total - t) * 100.).clamp(0., 100.),
                            up: 0.,
                        });
                }
            }
        }
        self.ticks = ticks;
        for (name, value) in members(&data, "sensors") {
            if let Some(value) = number(Some(value)) {
                self.series
                    .entry(format!("temp:{name}"))
                    .or_default()
                    .push(Point {
                        at,
                        down: value / 1000.,
                        up: 0.,
                    });
            }
        }
        self.live = Json2(data);
    }

    /// Load of every core in percent, once two samples exist.
    pub fn cores(&self) -> Vec<f64> {
        (0..self.ticks.len())
            .map_while(|n| self.rate(&format!("core:{n}")))
            .map(|p| p.down)
            .collect()
    }

    pub fn processor(&self) -> Option<f64> {
        let cores = self.cores();
        (!cores.is_empty()).then(|| cores.iter().sum::<f64>() / cores.len() as f64)
    }

    pub fn temperature(&self, name: &str) -> Option<f64> {
        num(self.live().get("sensors")?, name).map(|n| n / 1000.)
    }

    pub fn watts(&self) -> Option<f64> {
        num(self.live(), "power_uw")
            .filter(|n| *n >= 0.)
            .map(|n| n / 1e6)
    }

    /// Used and total bytes; "used" is what cannot be reclaimed.
    pub fn memory(&self) -> Option<(f64, f64)> {
        let memory = self.live().get("memory")?;
        let total = num(memory, "total").filter(|n| *n > 0.)?;
        let free = num(memory, "available").or_else(|| num(memory, "free"))?;
        Some(((total - free).max(0.), total))
    }

    pub fn connections(&self) -> Option<(f64, f64)> {
        let row = self.live().get("conntrack")?.as_array()?;
        Some((number(row.first())?, number(row.get(1))?))
    }

    pub fn radios(&self) -> Vec<Radio> {
        let mut radios: Vec<_> = list(self.base(), "radios")
            .iter()
            .map(|row| Radio {
                dev: text(row, "dev").to_owned(),
                ssid: text(row, "ssid").to_owned(),
                band: match (text(row, "band"), num(row, "frequency")) {
                    ("2g", _) => Band::Two,
                    ("5g", _) => Band::Five,
                    ("6g", _) => Band::Six,
                    (_, Some(f)) if f < 3000. => Band::Two,
                    (_, Some(f)) if f < 5935. => Band::Five,
                    (_, Some(_)) => Band::Six,
                    _ => Band::Unknown,
                },
                up: row.get("up") == Some(&Json::Bool(true)) && num(row, "channel").is_some(),
                channel: num(row, "channel").map(|n| n as i64),
                frequency: num(row, "frequency").map(|n| n as i64),
                width: width(text(row, "htmode")),
                mode: text(row, "htmode").to_owned(),
                power: num(row, "txpower").map(|n| n as i64),
                noise: num(row, "noise").filter(|n| *n < 0.).map(|n| n as i64),
                chip: text(row, "chip").to_owned(),
            })
            .collect();
        radios.sort_by(|a, b| b.band.cmp(&a.band).then_with(|| a.dev.cmp(&b.dev)));
        radios
    }

    pub fn ports(&self) -> Vec<Port> {
        let owned = |row: &Json, key| strings(row, key).into_iter().map(str::to_owned).collect();
        let mut ports: Vec<_> = list(self.base(), "ports")
            .iter()
            .map(|row| {
                let name = text(row, "name");
                let state = self
                    .live()
                    .get("devices")
                    .and_then(|d| d.get(name))
                    .and_then(Json::as_array)
                    .unwrap_or_default();
                let sum = |n: usize| Some(number(state.get(n))? + number(state.get(n + 1))?);
                Port {
                    name: name.to_owned(),
                    networks: owned(row, "networks"),
                    carrier: match state.get(6) {
                        Some(Json::Bool(up)) => Some(*up),
                        _ => None,
                    },
                    speed: number(state.get(7)).map(|n| n as i64),
                    full_duplex: match state.get(8).and_then(Json::as_str) {
                        Some("half") => Some(false),
                        Some("full") => Some(true),
                        _ => None,
                    },
                    counters: Counters {
                        bytes: sum(0),
                        errors: sum(2),
                        dropped: sum(4),
                    },
                }
            })
            .collect();
        if super::model::supported(self.base()) {
            let jacks = super::model::JACKS;
            ports.sort_by_key(|p| {
                jacks
                    .iter()
                    .position(|&jack| jack == p.name)
                    .unwrap_or(jacks.len())
            });
        } else {
            ports.sort_by_key(|p| !p.name.starts_with("wan"));
        }
        ports
    }

    /// Prefer the main IPv4 route, including point-to-point uplinks without
    /// a gateway. Older snapshots only carry gateway addresses.
    pub fn uplink(&self) -> Option<&Json> {
        let all = list(self.base(), "interfaces");
        all.iter()
            .filter(|row| {
                row.get("main") == Some(&Json::Bool(true))
                    || !text(row, "gw4").is_empty()
                    || !text(row, "gw6").is_empty()
            })
            .min_by_key(|row| (list(row, "ip4").is_empty(), text(row, "gw4").is_empty()))
            .or_else(|| {
                all.iter().find(|row| {
                    text(row, "name") == "wan" && row.get("up") == Some(&Json::Bool(false))
                })
            })
    }

    pub fn is_wan(&self, port: &Port) -> bool {
        self.uplink().is_some_and(|row| {
            let dev = physical_device(row);
            dev == port.name
                || (dev.is_empty() && port.networks.iter().any(|n| n == text(row, "name")))
        }) || text(self.base(), "scope") == "wan"
            && strings(self.base(), "uplink").contains(&port.name.as_str())
    }

    pub fn prefix(&self, wan: &Json) -> Option<&str> {
        let dev = physical_device(wan);
        let peers = list(self.base(), "interfaces").iter().filter(|row| {
            row.get("up") != Some(&Json::Bool(false))
                && (text(row, "name") == text(wan, "name")
                    || (!dev.is_empty()
                        && (physical_device(row) == dev
                            || physical_device(row) == text(wan, "dev"))))
        });
        peers
            .filter_map(|row| list(row, "prefix").first()?.as_str())
            .find(|p| !p.is_empty())
    }

    pub fn clients(&self) -> Vec<Client> {
        let radios = self.radios();
        let ports = self.ports();
        let fdb = members(self.base(), "fdb");
        let mut all: BTreeMap<String, Client> = BTreeMap::new();
        fn blank<'a>(all: &'a mut BTreeMap<String, Client>, mac: &str) -> &'a mut Client {
            all.entry(mac.to_owned()).or_insert_with(|| Client {
                mac: mac.to_owned(),
                name: String::new(),
                kind: Kind::Unknown,
                ip: String::new(),
                ip6: Vec::new(),
                presence: Presence::Offline,
                band: Band::Wired,
                ssid: String::new(),
                via: String::new(),
                signal: None,
                noise: None,
                since: None,
                link: None,
                mode: String::new(),
                streams: None,
                width: None,
                fixed: false,
                lease: None,
                rate: None,
                total: None,
            })
        }
        for row in list(self.base(), "hosts") {
            let client = blank(&mut all, text(row, "mac"));
            client.name = text(row, "name").to_owned();
            client.ip = text(row, "ip").to_owned();
            client.ip6 = strings(row, "ip6").into_iter().map(str::to_owned).collect();
            client.fixed = row.get("fixed") == Some(&Json::Bool(true));
            client.lease = num(row, "lease").map(|n| n as i64);
            if client.lease.is_some() && fdb.is_empty() {
                client.presence = Presence::Leased;
            }
        }
        for (mac, dev) in fdb {
            let Some(dev) = dev.as_str() else { continue };
            // A radio's own station list decides about wireless clients.
            if !ports
                .iter()
                .any(|p| p.name == dev && p.up() && !self.is_wan(p))
            {
                continue;
            }
            let client = blank(&mut all, mac);
            client.presence = Presence::Online;
            client.via = dev.to_owned();
        }
        for row in list(self.live(), "stations") {
            let mac = text(row, "mac");
            let client = blank(&mut all, mac);
            let int = |key| num(row, key).map(|n| n as i64);
            let radio = radios.iter().find(|r| r.dev == text(row, "dev"));
            client.presence = Presence::Online;
            client.band = radio.map_or(Band::Unknown, |r| r.band);
            client.ssid = radio.map_or(String::new(), |r| r.ssid.clone());
            client.via = text(row, "dev").to_owned();
            client.signal = int("signal").filter(|n| *n < 0);
            client.noise = int("noise").filter(|n| *n < 0);
            client.since = int("since");
            client.link = num(row, "tx_rate").zip(num(row, "rx_rate"));
            client.mode = text(row, "mode").to_owned();
            client.streams = int("nss");
            client.width = int("mhz");
            client.total = num(row, "tx").zip(num(row, "rx"));
            client.rate = self.rate(&format!("sta:{mac}"));
        }
        // One device behind a port owns that port's counters.
        for port in &ports {
            let mut behind = all
                .values_mut()
                .filter(|c| c.band == Band::Wired && c.via == port.name);
            if let (Some(client), None) = (behind.next(), behind.next()) {
                client.rate = self.rate(&format!("dev:{}", port.name)).map(|p| Point {
                    at: p.at,
                    down: p.up,
                    up: p.down,
                });
                client.link = port.speed.map(|s| (s as f64 * 1000., s as f64 * 1000.));
            }
        }
        let mut all: Vec<_> = all.into_values().collect();
        for client in &mut all {
            client.kind = Kind::guess(&client.name, client.band == Band::Wired);
        }
        all.sort_by(|a, b| {
            a.presence
                .cmp(&b.presence)
                .then_with(|| flow(b).total_cmp(&flow(a)))
                .then_with(|| a.mac.cmp(&b.mac))
        });
        all
    }
}

/// Bytes both ways, for ordering.
fn flow(client: &Client) -> f64 {
    client.total.map_or(0., |(down, up)| down + up)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::json::parse;

    pub const FULL: &str = r#"{"at":10000,"uptime":10,"time":1767000000,
     "host":"router","model":"Xiaomi Mi Router AX3000T","soc":"ARMv8 Processor rev 4","kernel":"6.12.1","board":"xiaomi,mi-router-ax3000t","release":"OpenWrt 25.12.7",
     "memory":{"total":1000,"free":100,"available":400,"cached":300},"root":{"total":1000,"used":100},"tmp":{"total":2000,"used":100},
     "cores":[[10,100],[20,100]],"sensors":{"cpu_thermal":59700,"mt7915_phy0":33000},"conntrack":[518,15360],
     "devices":{"wan":[1000,500,0,0,0,0,true,1000,"full"],"lan2":[0,0,1,2,3,4,true,100,"half"],"lan3":[0,0,0,0,0,0,false,null,null],"phy1-ap0":[5,5,0,0,0,0,true,null,null]},
     "stations":[{"mac":"02:00:00:00:00:01","dev":"phy1-ap0","signal":-46,"noise":-92,"since":90,"rx":1000,"tx":2000,"rx_rate":6000,"tx_rate":1200900,"mode":"he","nss":2,"mhz":80}],
     "scope":"wan","uplink":["wan"],
     "ports":[{"name":"lan2","networks":["lan"],"zones":["lan"]},{"name":"lan3","networks":["lan"],"zones":["lan"]},{"name":"wan","networks":["wan"],"zones":["wan"]}],
     "interfaces":[{"name":"lan","up":true,"proto":"static","dev":"br-lan","uptime":9,"ip4":["192.0.2.1/24"],"ip6":[],"prefix":[],"gw4":"","gw6":"","dns":[],"zone":"lan"},{"name":"wan","up":true,"proto":"dhcp","dev":"wan","uptime":9,"ip4":["198.51.100.2/24"],"ip6":[],"prefix":[],"gw4":"198.51.100.1","gw6":"","dns":["198.51.100.53"],"zone":"wan"}],
     "radios":[{"radio":"radio0","up":true,"dev":"phy0-ap0","ssid":"home","band":"2g","htmode":"HE20","channel":6,"frequency":2437,"txpower":20,"noise":-91},{"radio":"radio1","up":true,"dev":"phy1-ap0","ssid":"home","band":"5g","htmode":"HE80","channel":48,"frequency":5240,"txpower":23,"noise":-92}],
     "hosts":[{"mac":"02:00:00:00:00:01","name":"iPhone","ip":"192.0.2.21","ip6":[],"if":"lan","lease":60,"fixed":false},{"mac":"00:11:22:00:00:02","name":"nas","ip":"192.0.2.9","ip6":[],"if":"lan","lease":60,"fixed":true},{"mac":"00:11:22:00:00:03","name":"<b>tv","ip":"192.0.2.8","ip6":[],"if":"lan","lease":60,"fixed":false}],
     "fdb":{"02:00:00:00:00:01":"phy1-ap0","00:11:22:00:00:02":"lan2","00:11:22:00:00:09":"wan"}}"#;

    pub fn board() -> Board {
        let mut board = Board::default();
        board.ingest(parse(FULL).unwrap());
        let live = r#"{"at":12000,"uptime":12,"time":1767000002,"memory":{"total":1000,"available":400},"cores":[[60,200],[20,200]],"sensors":{"cpu_thermal":60000},"conntrack":[520,15360],
          "devices":{"wan":[251000,125500,0,0,0,0,true,1000,"full"],"lan2":[1000,3000,1,2,3,4,true,100,"half"],"lan3":[0,0,0,0,0,0,false,null,null]},
          "stations":[{"mac":"02:00:00:00:00:01","dev":"phy1-ap0","signal":-47,"noise":-92,"since":92,"rx":2000,"tx":252000,"rx_rate":6000,"tx_rate":1200900,"mode":"he","nss":2,"mhz":80}]}"#;
        board.ingest(parse(live).unwrap());
        board
    }

    #[test]
    fn rates_use_the_routers_clock_and_the_clients_direction() {
        let board = board();
        let wan = board.rate("wan").unwrap();
        assert_eq!((wan.down, wan.up), (1_000_000., 500_000.));
        let phone = board.rate("sta:02:00:00:00:00:01").unwrap();
        assert_eq!((phone.down, phone.up), (1_000_000., 4000.));
        assert_eq!(board.cores(), [50., 0.]);
        assert_eq!(board.processor(), Some(25.));
        assert_eq!(board.memory(), Some((600., 1000.)));
        assert_eq!(board.temperature("cpu_thermal"), Some(60.));
        assert_eq!(board.temperature("absent"), None);
    }

    #[test]
    fn a_reset_counter_or_a_pause_leaves_a_gap_instead_of_a_spike() {
        let mut board = board();
        let count = board.series("wan").unwrap().points().len();
        let sample = |at, rx| {
            parse(&format!(
                r#"{{"at":{at},"devices":{{"wan":[{rx},{rx},0,0,0,0,true,1000,"full"]}}}}"#
            ))
            .unwrap()
        };
        board.ingest(sample(14000, 10));
        assert_eq!(board.series("wan").unwrap().points().len(), count);
        board.ingest(sample(900_000, 9_000_000));
        assert_eq!(board.series("wan").unwrap().points().len(), count);
        board.ingest(sample(902_000, 9_000_250));
        assert_eq!(board.rate("wan").unwrap().down, 1000.);
    }

    #[test]
    fn only_current_samples_from_the_same_source_can_be_live() {
        let mut board = board();
        let sample = |at, rx, source| {
            parse(&format!(r#"{{"at":{at},"devices":{{"wan":[{rx},{rx},0,0,0,0,true,1000,"full","{source}"]}}}}"#)).unwrap()
        };
        board.ingest(sample(15000, 90000000, "mac"));
        assert_eq!(board.rate("wan"), None);
        board.ingest(sample(18000, 90003000, "mac"));
        assert_eq!(board.rate("wan").unwrap().down, 8000.);
        board.ingest(sample(21000, 100, "stack"));
        assert_eq!(board.rate("wan"), None);
        board.ingest(sample(24000, 3100, "stack"));
        assert_eq!(board.rate("wan").unwrap().down, 8000.);
        board.ingest(sample(900000, 999999, "stack"));
        assert_eq!(board.rate("wan"), None);
        board.ingest(sample(1000, 10, "stack"));
        assert!(board.series("wan").is_none());
    }

    #[test]
    fn chart_time_uses_unshifted_epoch_and_the_actual_sample_age() {
        let mut board = Board::default();
        board.ingest(parse(r#"{"unix_ms":1798715701750,"time":1798719301,"at":11750}"#).unwrap());
        assert_eq!(board.chart_time(10.), Some(1798715700.));
        board.ingest(parse(r#"{"time":1798719304,"at":14750}"#).unwrap());
        assert_eq!(board.chart_time(14.), None);
    }

    #[test]
    fn router_history_survives_reload_and_overlapping_polls_without_double_counting() {
        let snapshot = |first: i64, last: i64, full: bool| {
            let base = if full {
                r#""hosts":[],"scope":"wan","uplink":["wan"],"#
            } else {
                ""
            };
            let end = last * 2000;
            let points = (first..=last)
                .map(|i| format!("[{},100,50]", i * 2000))
                .collect::<Vec<_>>()
                .join(",");
            parse(&format!(r#"{{{base}"at":{},"devices":{{"wan":[1,2,0,0,0,0,true,1000,"full","mac"]}},"wan_history":{{"source":"mac","device":"wan","at":{end},"bytes":900,"covered":86400000,"points":[{points}]}}}}"#,end+600)).unwrap()
        };
        let mut board = Board::default();
        board.ingest(snapshot(1, 421, true));
        assert_eq!(board.internet_rate().unwrap().up, 50.);
        assert_eq!(board.port_series_key("wan"), "wan");
        assert_eq!(board.port_series_key("lan2"), "dev:lan2");
        for _ in 0..2 {
            board.ingest(snapshot(418, 423, false));
            let series = board.series("wan").unwrap();
            assert_eq!(series.points().len(), 421);
            assert_eq!(series.points().next().unwrap().at, 6.);
            assert_eq!(board.traffic_total(), Some((900., true)));
        }
        let mut reloaded = Board::default();
        reloaded.ingest(snapshot(3, 423, true));
        assert!(
            board
                .series("wan")
                .unwrap()
                .points()
                .eq(reloaded.series("wan").unwrap().points())
        );
        let mismatched = parse(
            &snapshot(3, 423, true)
                .to_compact()
                .replace(r#""source":"mac""#, r#""source":"stack""#),
        )
        .unwrap();
        let mut cold = Board::default();
        cold.ingest(mismatched);
        assert!(cold.internet_rate().is_none());
        assert_eq!(cold.port_series_key("wan"), "dev:wan");
    }

    #[test]
    fn a_different_route_does_not_inherit_earlier_port_traffic() {
        let mut board = board();
        assert!(board.usage.total().is_some());
        board.ingest(parse(r#"{"hosts":[],"at":15000,"scope":"wan","uplink":["lan2"],"devices":{"lan2":[72000,19000]}}"#).unwrap());
        assert!(board.rate("wan").is_none());
        assert!(board.usage.total().is_none());
        assert!(board.series("dev:wan").is_none());
        assert!(board.processor().is_none());
    }

    #[test]
    fn ppp_and_its_ipv6_sibling_share_the_physical_link() {
        let mut board = Board::default();
        board.ingest(
            parse(
                r#"{"hosts":[],"interfaces":[
            {"name":"lan","dev":"br-lan","prefix":["fd00::/48"]},
            {"name":"wan_6","dev":"pppoe-wan","prefix":["2001:db8::/60"],"gw6":"fe80::1"},
            {"name":"wan","dev":"pppoe-wan","base":"wan","ip4":["192.0.2.8/32"],"main":true}
        ]}"#,
            )
            .unwrap(),
        );
        let wan = board.uplink().unwrap();
        assert_eq!(physical_device(wan), "wan");
        assert_eq!(board.prefix(wan), Some("2001:db8::/60"));
    }

    #[test]
    fn presence_comes_from_the_link_and_not_from_a_lease() {
        let board = board();
        let clients = board.clients();
        let find = |name: &str| clients.iter().find(|c| c.name == name).unwrap();
        let phone = find("iPhone");
        assert_eq!((phone.presence, phone.band), (Presence::Online, Band::Five));
        assert_eq!(phone.total, Some((252_000., 2000.)));
        let nas = find("nas");
        assert_eq!((nas.presence, nas.via.as_str()), (Presence::Online, "lan2"));
        // The only device behind lan2 receives what the port sends.
        assert_eq!(nas.rate.unwrap().down, 12_000.);
        assert_eq!(board.history(nas).unwrap().last().down, 12_000.);
        assert_eq!(find("<b>tv").presence, Presence::Offline);
        // Devices of the provider's network are not clients.
        assert_eq!(clients.len(), 3);
    }

    #[test]
    fn a_lease_is_not_online_when_the_bridge_table_is_empty() {
        let mut board = Board::default();
        board.ingest(parse(r#"{"hosts":[{"mac":"00:11:22:00:00:02","name":"nas","lease":52}],"fdb":{},"scope":"ports","uplink":["lan2"],"at":1000,"devices":{"lan2":[1000,350]}}"#).unwrap());
        board.ingest(parse(r#"{"at":4000,"devices":{"lan2":[2000,650]}}"#).unwrap());
        let clients = board.clients();
        assert_eq!(clients[0].presence, Presence::Leased);
        assert!(!clients[0].online());
        assert!(board.rate("wan").is_some());
        assert!(board.internet_rate().is_none());
    }

    #[test]
    fn a_disconnected_client_leaves_no_curve() {
        let mut board = board();
        board.ingest(parse(r#"{"at":14000,"stations":[]}"#).unwrap());
        assert!(board.series("sta:02:00:00:00:00:01").is_none());
        assert!(board.radios().iter().all(|r| r.up));
    }

    #[test]
    fn ports_follow_the_case_and_missing_values_stay_missing() {
        let ports = board().ports();
        let names: Vec<_> = ports.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["wan", "lan2", "lan3"]);
        assert_eq!(ports[1].speed, Some(100));
        assert_eq!(ports[1].full_duplex, Some(false));
        assert_eq!(ports[2].full_duplex, None);
        assert_eq!(ports[1].counters.errors, Some(3.));
        assert_eq!(ports[2].speed, None);
        let empty = Board::default();
        assert!(empty.clients().is_empty() && empty.memory().is_none());
        assert!(empty.uplink().is_none() && empty.connections().is_none());
    }

    #[test]
    fn channel_width_is_read_from_the_mode() {
        for (mode, expected) in [("HE80", 80), ("VHT160", 160), ("HT40", 40), ("NOHT", 20)] {
            assert_eq!(width(mode), expected);
        }
    }
}
