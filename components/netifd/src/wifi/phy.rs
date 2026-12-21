//! nl80211 split dumps and the mac80211 PHY boundary. One aggregate per
//! wiphy number, one owned request socket per operation. No scan or station
//! enumeration. File and board lookups happen off the netifd owner loop.
use super::{invalid, read, schema::Fields, token, Result};
use crate::{config::parse_macaddr, device::format_macaddr};
use owrt_platform::genl::{self, wifi::*, Attr, AttrIter, Msg, Nls};
use owrt_ubus::json::Json;
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::Path;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum Band {
    Ghz2,
    Ghz5,
    Ghz60,
    Ghz6,
}

impl Band {
    pub fn parse(band: &str) -> Result<Self> {
        Ok(match band {
            "2g" => Self::Ghz2,
            "5g" => Self::Ghz5,
            "6g" => Self::Ghz6,
            "60g" => Self::Ghz60,
            _ => return Err(invalid()),
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Ghz2 => "2G",
            Self::Ghz5 => "5G",
            Self::Ghz60 => "60G",
            Self::Ghz6 => "6G",
        }
    }
    pub fn mode(self) -> &'static str {
        match self {
            Self::Ghz2 => "g",
            Self::Ghz60 => "ad",
            _ => "a",
        }
    }
    pub fn frequency(self, channel: u16) -> Option<u32> {
        let c = u32::from(channel);
        if c == 0 {
            return None;
        }
        Some(match self {
            Self::Ghz2 if c == 14 => 2484,
            Self::Ghz2 => 2407 + 5 * c,
            Self::Ghz5 if (182..=196).contains(&c) => 4000 + 5 * c,
            Self::Ghz5 => 5000 + 5 * c,
            Self::Ghz6 if c == 2 => 5935,
            Self::Ghz6 => 5950 + 5 * c,
            Self::Ghz60 => 56160 + 2160 * c,
        })
    }
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct Caps {
    pub ht: u16,
    pub vht: u32,
    pub ap_he_phy: [u8; 8],
    pub ap_he_mac: u8,
    pub he: Option<u8>,
    pub eht: Option<u8>,
    pub frequencies: Vec<(u32, bool)>,
}

#[derive(PartialEq, Eq)]
pub(super) struct Radio {
    pub index: u32,
    pub ranges: Vec<(u32, u32)>,
}
impl Radio {
    pub fn contains(&self, mhz: u32) -> bool {
        mhz.checked_mul(1000).is_some_and(|khz| {
            self.ranges
                .iter()
                .any(|&(first, last)| (first..=last).contains(&khz))
        })
    }
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct Wiphy {
    pub name: String,
    pub rx: Option<u32>,
    pub tx: Option<u32>,
    pub gcmp256: bool,
    pub softmac: bool,
    pub bands: BTreeMap<Band, Caps>,
    pub radios: Vec<Radio>,
}

fn attr(parent: Attr<'_>, id: u16) -> Option<Attr<'_>> {
    parent.nested().find(|a| a.nla_type() == id)
}

impl Caps {
    fn update(&mut self, band: Attr<'_>) {
        let view = BandView::parse(band);
        if let Some(ht) = view.ht {
            self.ht = ht;
        }
        if let Some(vht) = view.vht {
            self.vht = vht;
        }
        if let Some(freqs) = view.frequencies {
            for f in freqs.nested() {
                let Some(mhz) = attr(f, NL80211_FREQUENCY_ATTR_FREQ).map(|a| a.get_u32()) else {
                    continue;
                };
                if mhz > 0 {
                    self.frequencies
                        .push((mhz, attr(f, NL80211_FREQUENCY_ATTR_DISABLED).is_some()));
                }
            }
        }
        for info in view.interfaces() {
            let Some(he) = info.he_phy else {
                continue;
            };
            *self.he.get_or_insert(0) |= he.get_u8();
            if let Some(eht) = info.eht_phy {
                *self.eht.get_or_insert(0) |= eht.get_u8();
            }
            if info
                .types
                .and_then(|ifs| attr(ifs, NL80211_IFTYPE_AP))
                .is_some()
            {
                let len = he.data.len().min(self.ap_he_phy.len());
                self.ap_he_phy.fill(0);
                self.ap_he_phy[..len].copy_from_slice(&he.data[..len]);
                self.ap_he_mac = info.he_mac.map_or(0, |m| m.get_u8());
            }
        }
    }
}

impl Wiphy {
    pub(super) fn update(&mut self, attrs: &[u8]) {
        for a in AttrIter::new(attrs) {
            match a.nla_type() {
                NL80211_ATTR_SOFTWARE_IFTYPES => {
                    self.softmac |= attr(a, NL80211_IFTYPE_MONITOR).is_some();
                }
                NL80211_ATTR_WIPHY_NAME => {
                    if let Ok(name) = std::ffi::CStr::from_bytes_until_nul(a.data) {
                        if let Ok(s) = name.to_str() {
                            self.name = s.into();
                        }
                    }
                }
                NL80211_ATTR_WIPHY_ANTENNA_AVAIL_TX => self.tx = Some(a.get_u32()),
                NL80211_ATTR_WIPHY_ANTENNA_AVAIL_RX => self.rx = Some(a.get_u32()),
                NL80211_ATTR_CIPHER_SUITES => {
                    self.gcmp256 |= a
                        .data
                        .as_chunks::<4>()
                        .0
                        .contains(&0x000fac09u32.to_ne_bytes())
                }
                NL80211_ATTR_WIPHY_BANDS => {
                    for b in a.nested() {
                        let band = match b.nla_type() {
                            0 => Band::Ghz2,
                            1 => Band::Ghz5,
                            2 => Band::Ghz60,
                            3 => Band::Ghz6,
                            _ => continue,
                        };
                        self.bands.entry(band).or_default().update(b);
                    }
                }
                NL80211_ATTR_WIPHY_RADIOS => {
                    for r in a.nested() {
                        let Some(idx) = attr(r, NL80211_WIPHY_RADIO_ATTR_INDEX) else {
                            continue;
                        };
                        let ranges = r
                            .nested()
                            .filter(|a| a.nla_type() == NL80211_WIPHY_RADIO_ATTR_FREQ_RANGE)
                            .filter_map(|range| {
                                Some((
                                    attr(range, NL80211_WIPHY_RADIO_FREQ_ATTR_START)?.get_u32(),
                                    attr(range, NL80211_WIPHY_RADIO_FREQ_ATTR_END)?.get_u32(),
                                ))
                            })
                            .collect();
                        self.radios.push(Radio {
                            index: idx.get_u32(),
                            ranges,
                        });
                    }
                }
                _ => {}
            }
        }
    }
}

fn kernel_error(rc: i32) -> io::Error {
    io::Error::from_raw_os_error(rc.saturating_abs())
}

pub(super) struct Kernel(Nls);
impl Kernel {
    pub fn open(until: Instant) -> Result<Self> {
        genl::connect(Some(until)).map(Self).map_err(kernel_error)
    }
    pub fn message(&self, command: u8, flags: u16) -> Msg {
        Msg::new(self.0.nl80211, command, flags)
    }
    pub fn send(&mut self, message: Msg, receive: &mut dyn FnMut(&genl::Nlmsg)) -> Result<()> {
        match genl::send_on(&mut self.0, message, receive) {
            0 => Ok(()),
            rc => Err(kernel_error(rc)),
        }
    }
    pub fn dump(&mut self, id: Option<u32>) -> Result<BTreeMap<u32, Wiphy>> {
        let mut req = self.message(NL80211_CMD_GET_WIPHY, genl::NLM_F_DUMP);
        req.put_flag(NL80211_ATTR_SPLIT_WIPHY_DUMP);
        if let Some(idx) = id {
            req.put_u32(NL80211_ATTR_WIPHY, idx);
        }
        let mut phys = BTreeMap::<u32, Wiphy>::new();
        // Runtime bound on retained multipart data, not a radio count.
        let mut remaining = super::FILE_LIMIT;
        let mut overflow = false;
        self.send(req, &mut |reply| {
            let attrs = reply.genl_attrs();
            let Some(idx) = AttrIter::new(attrs)
                .find(|a| a.nla_type() == NL80211_ATTR_WIPHY && a.data.len() == 4)
                .map(|a| a.get_u32())
            else {
                return;
            };
            if id.is_some_and(|i| i != idx) {
                return;
            }
            if attrs.len() > remaining {
                overflow = true;
                return;
            }
            remaining -= attrs.len();
            phys.entry(idx).or_default().update(attrs);
        })?;
        if overflow || phys.values().any(|phy| !token(&phy.name)) {
            return Err(invalid());
        }
        Ok(phys)
    }
    fn set(&mut self, index: u32, fill: impl FnOnce(&mut Msg)) -> Result<()> {
        let mut msg = self.message(NL80211_CMD_SET_WIPHY, 0);
        msg.put_u32(NL80211_ATTR_WIPHY, index);
        fill(&mut msg);
        self.send(msg, &mut |_| {})
    }
    pub fn rename(&mut self, index: u32, name: &str) -> Result<()> {
        self.set(index, |m| m.put_string(NL80211_ATTR_WIPHY_NAME, name))
    }
    /// Preserve the independent best-effort iw command boundaries. Unsupported
    /// optional settings must not prevent unrelated settings reaching the driver.
    pub fn tune(&mut self, index: u32, antennas: Option<(u32, u32)>, c: &Fields, release7: bool) {
        for setting in settings(antennas, c, release7) {
            let _ = self.set(index, |m| setting.encode(m));
        }
    }
}

/// Keep each independent iw operation independently fallible. In particular
/// TX/RX antenna masks belong to the same kernel request, as do mode and
/// mBm for fixed TX power. Do not mix hostapd dBm and nl80211 mBm.
pub(super) enum Setting {
    Antenna { tx: u32, rx: u32 },
    Coverage(u8),
    AutoPower,
    FixedPower(i32),
    Frag(u32),
    Rts(u32),
}

impl Setting {
    pub fn encode(self, m: &mut Msg) {
        match self {
            Self::Antenna { tx, rx } => {
                m.put_u32(NL80211_ATTR_WIPHY_ANTENNA_TX, tx);
                m.put_u32(NL80211_ATTR_WIPHY_ANTENNA_RX, rx);
            }
            Self::Coverage(n) => m.put_u8(NL80211_ATTR_WIPHY_COVERAGE_CLASS, n),
            Self::AutoPower => m.put_u32(NL80211_ATTR_WIPHY_TX_POWER_SETTING, 0),
            Self::FixedPower(mbm) => {
                m.put_u32(NL80211_ATTR_WIPHY_TX_POWER_SETTING, 2);
                m.put_u32(NL80211_ATTR_WIPHY_TX_POWER_LEVEL, mbm as u32);
            }
            Self::Frag(n) => m.put_u32(NL80211_ATTR_WIPHY_FRAG_THRESHOLD, n),
            Self::Rts(n) => m.put_u32(NL80211_ATTR_WIPHY_RTS_THRESHOLD, n),
        }
    }
}

pub(super) fn settings(
    antennas: Option<(u32, u32)>,
    c: &Fields,
    release7: bool,
) -> impl Iterator<Item = Setting> {
    let coverage = u32::try_from(c.number("distance"))
        .ok()
        .and_then(|d| u8::try_from(d.div_ceil(450)).ok());
    let power = c
        .number("txpower")
        .checked_mul(100)
        .and_then(|v| i32::try_from(v).ok());
    let threshold = |key| u32::try_from(c.number(key)).ok().filter(|n| *n != 0);
    [
        antennas.map(|(tx, rx)| Setting::Antenna { tx, rx }),
        coverage.map(Setting::Coverage),
        power.map(|n| {
            if n == 0 && !(release7 && c.has("txpower")) {
                Setting::AutoPower
            } else {
                Setting::FixedPower(n)
            }
        }),
        threshold("frag").map(Setting::Frag),
        threshold("rts").map(Setting::Rts),
    ]
    .into_iter()
    .flatten()
}

pub(super) struct Identity {
    pub index: u32,
    pub name: String,
    pub path: String,
    pub mac: String,
    pub mask: String,
    pub addresses: Vec<String>,
}

impl Identity {
    pub fn all() -> Result<Vec<Self>> {
        Self::scan(Path::new("/sys/class/ieee80211"))
    }

    pub(super) fn scan(root: &Path) -> Result<Vec<Self>> {
        // /etc/init.d/boot invokes wifi config *before* kmodloader. A
        // missing class is normal then. A device disappearing mid-scan is
        // not an empty class and must not commit an incomplete generation.
        let entries = match std::fs::read_dir(root) {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|_| invalid())?;
            if !token(&name) {
                continue;
            }
            let base = entry.path();
            let path = base
                .join("device")
                .canonicalize()?
                .to_string_lossy()
                .into_owned();
            let field = |key: &str| read(&base.join(key)).unwrap_or_default().trim().to_owned();
            let index = field("index").parse().map_err(|_| invalid())?;
            out.push(Self {
                name,
                path,
                index,
                mac: field("macaddress"),
                mask: field("address_mask"),
                addresses: field("addresses").lines().map(String::from).collect(),
            });
        }
        out.sort_by_key(|i| i.index);
        Ok(out)
    }

    pub fn board_path(&self, all: &[Identity]) -> String {
        let path = self
            .path
            .strip_prefix("/sys/devices/")
            .unwrap_or(&self.path);
        let suffix = all
            .iter()
            .filter(|p| p.path == self.path && p.index < self.index)
            .count();
        Projection::Board.phy_path(path, suffix)
    }

    /// Keep the release's b1/b5/add carry convention, including a radio's
    /// fallback stride. Invalid or unrepresentable addresses fail closed.
    pub fn mac(
        &self,
        base: &str,
        radio: i32,
        mut idx: u32,
        global: u32,
        mbssid: bool,
    ) -> Result<String> {
        let mut mask = parse_macaddr(&self.mask).ok_or_else(invalid)?;
        if mask == [0; 6] {
            mask = [0xff; 6];
        }
        let mut addr = if base.is_empty() { &self.mac } else { base };
        let use_global = !mbssid && idx < global;
        if base.is_empty() && mask == [0xff; 6] && (radio > 0 || idx >= global) {
            if radio >= 0 {
                if let Some(value) = self.addresses.get(radio as usize).filter(|_| radio != 0) {
                    addr = value;
                } else {
                    idx = idx
                        .checked_add((radio as u32).checked_mul(16).ok_or_else(invalid)?)
                        .ok_or_else(invalid)?;
                }
            } else if let Some(value) = self.addresses.get(idx as usize) {
                parse_macaddr(value).ok_or_else(invalid)?;
                return Ok(value.clone());
            }
        }
        let mut octets = parse_macaddr(addr).ok_or_else(invalid)?;
        if idx == 0 && !mbssid {
            return Ok(addr.into());
        }
        if mbssid || (!use_global && mask[0] == 0 && mask[5] < 0xff) {
            if mbssid {
                octets[0] |= 2;
            }
            octets[5] ^= u8::try_from(idx).map_err(|_| invalid())?;
        } else if !use_global && mask[0] > 0 {
            if octets[0] & 2 == 0 {
                idx = idx.checked_sub(1).ok_or_else(invalid)?;
            }
            octets[0] |= 2;
            octets[0] ^=
                u8::try_from(idx.checked_mul(4).ok_or_else(invalid)?).map_err(|_| invalid())?;
        } else {
            for octet in octets[1..].iter_mut().rev() {
                let next = u32::from(*octet).checked_add(idx).ok_or_else(invalid)?;
                *octet = next as u8;
                if next < 256 {
                    break;
                }
            }
        }
        Ok(format_macaddr(&octets))
    }
}

pub(super) fn random_mac() -> Result<String> {
    let mut bytes = [0; 6];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    bytes[0] = (bytes[0] & !1) | 2;
    Ok(format_macaddr(&bytes))
}

pub(super) fn resolve<'a>(
    all: &'a [Identity],
    board: &Json,
    cfg: &Fields,
    release7: bool,
) -> Result<(&'a Identity, String)> {
    if release7 {
        return resolve_by(all, board, cfg, |id| Some(id.mac.to_ascii_lowercase()));
    }
    resolve_by(all, board, cfg, |id| {
        // Historical 25.12.6 wifi.utils.find_phy and hostap/common.uc use different attributes:
        // "macaddr" is a raw selector, "macaddress" is the trimmed address
        // seed. Substituting the latter can steal a BSS from a named PHY.
        let path = format!("/sys/class/ieee80211/{}/macaddr", id.name);
        read(Path::new(&path)).ok()
    })
}

pub(super) fn resolve_by<'a>(
    all: &'a [Identity],
    board: &Json,
    cfg: &Fields,
    selector: impl Fn(&Identity) -> Option<String>,
) -> Result<(&'a Identity, String)> {
    let by_path = |s: &str| {
        let (path, offset) = s.split_once('+').unwrap_or((s, "0"));
        if path.is_empty() {
            return None;
        }
        all.iter()
            .filter(|p| p.path.ends_with(path))
            .nth(offset.parse().ok()?)
    };
    let wlan = board.get("wlan");
    if let Some(p) = by_path(cfg.string("path")) {
        if let Some(Json::Object(list)) = wlan {
            if list.iter().all(|(name, _)| name != &p.name) {
                for (name, data) in list {
                    if token(name)
                        && data
                            .get("path")
                            .and_then(Json::as_str)
                            .is_some_and(|path| !path.is_empty() && p.path.ends_with(path))
                    {
                        return Ok((p, name.clone()));
                    }
                }
            }
        }
        return Ok((p, p.name.clone()));
    }
    if let Some(mac) = cfg.text("macaddr") {
        let mac = mac.to_ascii_lowercase();
        if let Some(p) = all.iter().find(|p| selector(p).as_deref() == Some(&mac)) {
            return Ok((p, p.name.clone()));
        }
    }
    let name = cfg.string("phy");
    if !token(name) {
        return Err(invalid());
    }
    let id = all
        .iter()
        .find(|p| p.name == name)
        .or_else(|| by_path(wlan?.get(name)?.get("path")?.as_str()?))
        .ok_or_else(invalid)?;
    Ok((id, name.into()))
}

pub(super) fn board() -> Result<Json> {
    owrt_ubus::json::parse(&read(Path::new("/etc/board.json"))?).map_err(|_| invalid())
}
