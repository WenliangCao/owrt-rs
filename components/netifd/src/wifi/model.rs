//! One immutable UCI generation in, one complete radio plan out. No
//! subprocess, file publication, ubus mutation or interface creation here.
use super::{
    ap, invalid,
    phy::{self, Band, Identity, Wiphy},
    radio,
    schema::{Fields, Schemas},
    sta, token, Result, FILE_LIMIT,
};
use owrt_ubus::json::Json;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn members(value: Option<&Json>) -> &[(String, Json)] {
    match value {
        Some(Json::Object(list)) => list,
        _ => &[],
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum Mode {
    Ap,
    Sta,
    Adhoc,
    Mesh,
    Monitor,
}

impl Mode {
    fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "ap" => Self::Ap,
            "sta" => Self::Sta,
            "adhoc" => Self::Adhoc,
            "mesh" => Self::Mesh,
            "monitor" => Self::Monitor,
            _ => return Err(invalid()),
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Ap => "ap",
            Self::Sta => "sta",
            Self::Adhoc => "adhoc",
            Self::Mesh => "mesh",
            Self::Monitor => "monitor",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Address {
    Default,
    Explicit,
    Random,
}

pub(super) struct Interface {
    pub section: String,
    pub name: String,
    pub mode: Mode,
    pub address: Address,
    pub bridge: Option<String>,
    pub bridge_ifname: Option<String>,
    pub fields: Fields,
    pub vlans: Vec<(String, Fields)>,
    pub stations: Vec<Fields>,
    pub transition: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Target {
    pub phy: String,
    pub radio: i32,
}

impl Target {
    pub fn new(phy: &str, radio: i64) -> Result<Self> {
        if !token(phy) || !(-1..=31).contains(&radio) {
            return Err(invalid());
        }
        Ok(Self {
            phy: phy.into(),
            radio: radio as i32,
        })
    }
    pub fn from_record(data: &Json) -> Result<Self> {
        let phy = data.get("phy").and_then(Json::as_str).ok_or_else(invalid)?;
        let radio = match data.get("radio") {
            Some(Json::Int(n)) => *n,
            None | Some(Json::Null) => -1,
            _ => return Err(invalid()),
        };
        Self::new(phy, radio)
    }
    pub fn name(&self, sep: char) -> String {
        if self.radio < 0 {
            self.phy.clone()
        } else {
            format!("{}{sep}{}", self.phy, self.radio)
        }
    }
    pub fn hostapd(&self) -> String {
        format!("/var/run/hostapd-{}.conf", self.name('.'))
    }
    pub fn fields(&self) -> Vec<(String, Json)> {
        vec![
            ("phy".into(), Json::Str(self.phy.clone())),
            ("radio".into(), Json::Int(self.radio.into())),
        ]
    }
}

pub(super) struct Device {
    pub target: Target,
    pub band: Band,
    pub channel: u16,
    pub tx: u32,
    pub rx: u32,
    pub fields: Fields,
    pub country: Option<String>,
}

impl Device {
    pub fn record(&self) -> Vec<(String, Json)> {
        let mut fields = self.target.fields();
        fields.push(("txantenna".into(), Json::Int(self.tx.into())));
        fields.push(("rxantenna".into(), Json::Int(self.rx.into())));
        fields
    }
    pub fn reset_needed(&self, previous: &Json) -> bool {
        Target::from_record(previous).as_ref().ok() != Some(&self.target)
            || [("txantenna", self.tx), ("rxantenna", self.rx)]
                .iter()
                .any(|(name, v)| !matches!(previous.get(name),Some(Json::Int(n)) if *n as u32==*v))
    }
    pub fn freq(&self) -> Option<u32> {
        self.band.frequency(self.channel)
    }
}

pub(super) struct Setup {
    pub device: Device,
    pub interfaces: Vec<Interface>,
}

fn ifname(s: &str) -> Result<String> {
    if s.len() > 15 || !token(s) {
        return Err(invalid());
    }
    Ok(s.into())
}

fn config(record: &Json) -> Result<Fields> {
    Fields::parse(record.get("config").ok_or_else(invalid)?)
}

impl Setup {
    pub fn prepare(
        input: &Json,
        country: Option<String>,
        id: &Identity,
        phy: &str,
        schemas: &Schemas,
    ) -> Result<Self> {
        let mut fields = config(input)?;
        if !fields.enabled("band") {
            fields.set(
                "band",
                match fields.string("hwmode") {
                    "a" | "11a" => "5g",
                    "ad" | "11ad" => "60g",
                    _ => "2g",
                },
            );
        }
        fields.remove("hwmode");
        schemas.device.validate(&mut fields)?;
        let band = Band::parse(fields.string("band"))?;
        let channel = match fields.string("channel") {
            "" | "auto" => 0,
            _ => u16::try_from(fields.number("channel")).map_err(|_| invalid())?,
        };
        let target = Target::new(phy, fields.number("radio"))?;
        let prefix = fields
            .text("ifname_prefix")
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("{}-", target.name('.')));
        let mut counts = BTreeMap::<Mode, u32>::new();
        let mut names = BTreeSet::new();
        let mut next_mac = 0;
        let mut interfaces = Vec::new();
        let global = u32::try_from(fields.number("num_global_macaddr")).map_err(|_| invalid())?;
        let base = fields.string("macaddr_base");
        for (_, v) in members(input.get("interfaces")) {
            let section = v.get("name").and_then(Json::as_str).ok_or_else(invalid)?;
            let mut cfg = config(v)?;
            let mode = Mode::parse(cfg.string("mode"))?;
            let idx = counts.entry(mode).or_default();
            let name = if let Some(n) = cfg.text("ifname").filter(|s| !s.is_empty()) {
                ifname(n)?
            } else {
                ifname(&format!("{prefix}{}{idx}", mode.label()))?
            };
            *idx += 1;
            if !names.insert(name.clone()) {
                return Err(invalid());
            }
            let transition = if cfg.string("encryption") == "owe" && cfg.enabled("owe_transition") {
                let other = ifname(&format!("{prefix}{}{idx}", mode.label()))?;
                *idx += 1;
                if !names.insert(other.clone()) {
                    return Err(invalid());
                }
                Some(other)
            } else {
                None
            };
            let mut stations = vec![];
            let mut vlans = vec![];
            if mode == Mode::Ap {
                for (_, sta) in members(v.get("stas")) {
                    let mut station = config(sta)?;
                    schemas.station.validate(&mut station)?;
                    stations.push(station);
                }
                for (_, vlan) in members(v.get("vlans")) {
                    let name = vlan
                        .get("name")
                        .and_then(Json::as_str)
                        .ok_or_else(invalid)?;
                    // The pinned handler validates stations, not VLANs.
                    vlans.push((name.into(), config(vlan)?));
                }
            }
            let address = if mode == Mode::Monitor {
                Address::Explicit
            } else {
                schemas.iface.validate(&mut cfg)?;
                match cfg.string("macaddr") {
                    "" => {
                        let mac =
                            id.mac(base, target.radio, next_mac, global, cfg.enabled("mbssid"))?;
                        next_mac += 1;
                        cfg.set("macaddr", mac);
                        Address::Default
                    }
                    "random" => {
                        cfg.set("macaddr", phy::random_mac()?);
                        Address::Random
                    }
                    explicit => {
                        crate::config::parse_macaddr(explicit).ok_or_else(invalid)?;
                        Address::Explicit
                    }
                }
            };
            let bridge = |key| v.get(key).and_then(Json::as_str).map(String::from);
            interfaces.push(Interface {
                section: section.into(),
                name,
                mode,
                address,
                fields: cfg,
                bridge: bridge("bridge"),
                bridge_ifname: bridge("bridge-ifname"),
                stations,
                vlans,
                transition,
            });
        }
        if interfaces
            .iter()
            .any(|v| !matches!(v.mode, Mode::Ap | Mode::Monitor))
        {
            fields.flag("noscan", true);
        }
        let antenna = |key| {
            if fields.has(key) {
                u32::try_from(fields.number(key)).map_err(|_| invalid())
            } else {
                Ok(u32::MAX)
            }
        };
        let device = Device {
            target,
            band,
            channel,
            tx: antenna("txantenna")?,
            rx: antenna("rxantenna")?,
            fields,
            country,
        };
        Ok(Self { device, interfaces })
    }

    pub fn render(&self, phy: &Wiphy, mesh: bool, ca_bundle: bool) -> Result<Plan> {
        let d = &self.device;
        let mut out = Plan::default();
        let mut has_sta = false;
        for v in &self.interfaces {
            if v.mode != Mode::Monitor {
                out.ifnames.push((v.section.clone(), v.name.clone()));
            }
            match v.mode {
                Mode::Ap => continue,
                Mode::Monitor => {}
                Mode::Adhoc if d.freq().is_some() => {}
                Mode::Mesh if !mesh => {}
                _ => {
                    has_sta = true;
                    let (contents, entry) = sta::render(d, v, phy, ca_bundle)?;
                    out.file(sta::path(v), contents, true)?;
                    out.supplicant.push(entry);
                    continue;
                }
            }
            out.wdev.push(sta::wdev(v, d));
        }
        let mut config = radio::radio(d, phy)?;
        for v in self.interfaces.iter().filter(|v| v.mode == Mode::Ap) {
            ap::bss(&mut config, d, v, phy, has_sta, &mut out)?;
            out.ap = true;
        }
        out.file(d.target.hostapd(), config.finish(), true)?;
        Ok(out)
    }
}

pub(super) struct File {
    pub path: String,
    pub bytes: String,
    pub rotate: bool,
}

#[derive(Default)]
pub(super) struct Plan {
    pub ifnames: Vec<(String, String)>,
    pub files: Vec<File>,
    pub supplicant: Vec<Json>,
    pub wdev: Vec<Json>,
    pub ap: bool,
    size: usize,
}

impl Plan {
    pub fn file(&mut self, path: String, bytes: String, rotate: bool) -> Result<()> {
        self.size = self
            .size
            .checked_add(bytes.len())
            .filter(|n| *n <= FILE_LIMIT)
            .ok_or_else(invalid)?;
        if self.files.iter().any(|file| file.path == path) {
            return Err(invalid());
        }
        self.files.push(File {
            path,
            bytes,
            rotate,
        });
        Ok(())
    }
}

/// wpad's text format has an order and allows repeated keys. It is not a map.
#[derive(Default)]
pub(super) struct Lines(String);
impl Lines {
    pub fn raw(&mut self, line: &str) {
        self.0.push_str(line);
        self.0.push('\n');
    }
    pub fn line(&mut self, name: &str, value: impl std::fmt::Display) {
        use std::fmt::Write as _;
        let _ = writeln!(self.0, "{name}={value}");
    }
    pub fn quoted(&mut self, name: &str, value: &str) {
        if value.bytes().any(|b| !(32..128).contains(&b)) {
            self.line(name, super::schema::hex(value.as_bytes()));
        } else {
            self.line(name, format_args!("\"{value}\""));
        }
    }
    pub fn keys(&mut self, c: &Fields, keys: &str) {
        for key in keys.split_ascii_whitespace() {
            if let Some(v) = c.get(key) {
                match v {
                    Json::Str(s) => self.line(key, s),
                    Json::Int(n) => self.line(key, n),
                    Json::Bool(b) => self.line(key, i32::from(*b)),
                    Json::Float(n) => self.line(key, n),
                    Json::Array(values) => {
                        self.0.push_str(key);
                        self.0.push('=');
                        for (i, item) in values.iter().enumerate() {
                            if i > 0 {
                                self.0.push(' ');
                            }
                            if let Some(s) = item.as_str() {
                                self.0.push_str(s);
                            } else {
                                self.0.push_str(&item.to_compact());
                            }
                        }
                        self.0.push('\n');
                    }
                    _ => {}
                }
            }
        }
    }
    pub fn finish(self) -> String {
        self.0
    }
}
