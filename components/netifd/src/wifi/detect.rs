//! Board and UCI discovery for boot and ieee80211 hotplug. Both clients
//! serialize on the same short-lived advisory lock. No ubus service is
//! required for discovery; boot calls it before network is ready.
use super::{
    invalid,
    model::members,
    phy::{self, Band, Caps, Identity, Kernel, Radio, Wiphy},
    runtime::replace,
    Result,
};
use owrt_platform::genl::wifi::Projection;
use owrt_ubus::json::Json;
use owrt_uci::{
    context::Context,
    file,
    model::{OptionValue, Package, Ptr, Section},
    ops,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

fn text(value: &str) -> Json {
    Json::Str(value.into())
}
fn number(value: u32) -> Json {
    Json::Int(value.into())
}
fn channel(frequency: u32) -> u32 {
    i32::try_from(frequency)
        .ok()
        .map(|n| Projection::Board.channel(n))
        .unwrap_or(0)
        .max(0) as u32
}

fn band_info(band: Band, caps: &Caps) -> Json {
    let mut fields = Vec::new();
    let mut modes = vec![text("NOHT")];
    let ht = caps.ht != 0;
    let vht = caps.vht != 0;
    let he = caps.he.unwrap_or(0);
    let eht = caps.eht.unwrap_or(0);
    let wide = band != Band::Ghz2;
    let vht160 = caps.vht & 12 != 0;
    for (name, available) in [
        ("ht", ht),
        ("vht", vht),
        ("he", caps.he.is_some()),
        ("eht", caps.eht.is_some()),
    ] {
        if available {
            fields.push((name.into(), Json::Bool(true)));
            modes.push(Json::Str(format!("{}20", name.to_ascii_uppercase())));
        }
    }
    let width = if (wide && he & 24 != 0) || vht160 {
        160
    } else if (wide && he & 4 != 0) || vht {
        80
    } else if caps.ht & 2 != 0 || he & 2 != 0 {
        40
    } else {
        20
    };
    fields.push(("max_width".into(), number(width)));
    if caps.ht & 2 != 0 {
        modes.push(text("HT40"));
        if vht {
            modes.push(text("VHT40"));
        }
    }
    if he & 2 != 0 {
        modes.push(text("HE40"));
        if eht != 0 {
            modes.push(text("EHT40"));
        }
    }
    if wide {
        for (name, ok) in [
            ("HE40", he & 4 != 0),
            ("EHT40", eht != 0 && he & 4 != 0),
            ("VHT80", vht),
            ("HE80", he & 4 != 0),
            ("EHT80", eht != 0 && he & 4 != 0),
            ("VHT160", vht160),
            ("HE160", he & 24 != 0),
            ("EHT160", eht != 0 && he & 24 != 0),
            ("EHT320", eht & 2 != 0),
        ] {
            if ok {
                modes.push(text(name));
            }
        }
    }
    fields.push(("modes".into(), Json::Array(modes)));
    if let Some(ch) = caps
        .frequencies
        .iter()
        .filter(|(_, disabled)| !*disabled)
        .map(|(f, _)| channel(*f))
        .find(|n| *n > 0)
    {
        fields.push(("default_channel".into(), number(ch)));
    }
    Json::Object(fields)
}

fn radio_info(phy: &Wiphy, r: &Radio) -> Option<Json> {
    let ranges = r
        .ranges
        .iter()
        .copied()
        .filter(|(_, end)| *end > 2_000_000)
        .map(|(a, b)| Json::Array(vec![number(a), number(b)]))
        .collect::<Vec<_>>();
    if ranges.is_empty() {
        return None;
    }
    let mut bands = vec![];
    for (band, caps) in &phy.bands {
        if !caps.frequencies.iter().any(|(f, _)| r.contains(*f)) {
            continue;
        }
        let default = caps
            .frequencies
            .iter()
            .find(|(f, off)| !*off && r.contains(*f))
            .map(|(f, _)| ("default_channel".into(), number(channel(*f))));
        bands.push((
            band.label().into(),
            Json::Object(default.into_iter().collect()),
        ));
    }
    Some(Json::Object(vec![
        ("index".into(), number(r.index)),
        ("freq_ranges".into(), Json::Array(ranges)),
        ("bands".into(), Json::Object(bands)),
    ]))
}

fn info(phy: &Wiphy) -> Json {
    let bands = phy
        .bands
        .iter()
        .filter(|(_, caps)| !caps.frequencies.is_empty())
        .map(|(b, c)| (b.label().into(), band_info(*b, c)))
        .collect();
    let radios = phy
        .radios
        .iter()
        .filter_map(|r| radio_info(phy, r))
        .collect();
    Json::Object(vec![
        ("antenna_rx".into(), phy.rx.map_or(Json::Null, number)),
        ("antenna_tx".into(), phy.tx.map_or(Json::Null, number)),
        ("bands".into(), Json::Object(bands)),
        ("radios".into(), Json::Array(radios)),
    ])
}

pub(super) fn refresh(
    board: &mut Json,
    ids: &[Identity],
    phys: &BTreeMap<u32, Wiphy>,
) -> Result<()> {
    let Json::Object(top) = board else {
        return Err(invalid());
    };
    if top.iter().all(|(k, _)| k != "wlan") {
        if phys.is_empty() {
            return Ok(());
        }
        top.push(("wlan".into(), Json::Object(vec![])));
    }
    let Some((_, Json::Object(wlan))) = top.iter_mut().find(|(k, _)| k == "wlan") else {
        return Err(invalid());
    };
    wlan.retain(|(name, _)| !name.starts_with("phy"));
    for (_, item) in &mut *wlan {
        if let Json::Object(obj) = item {
            obj.retain(|(k, _)| k != "info");
        }
    }
    for (idx, phy) in phys {
        let id = ids
            .iter()
            .find(|p| p.index == *idx && p.name == phy.name)
            .ok_or_else(invalid)?;
        let path = id.board_path(ids);
        let value = info(phy);
        if let Some((_, Json::Object(fields))) = wlan
            .iter_mut()
            .find(|(_, item)| item.get("path").and_then(Json::as_str) == Some(&path))
        {
            fields.push(("info".into(), value));
        } else {
            wlan.push((
                phy.name.clone(),
                Json::Object(vec![("path".into(), text(&path)), ("info".into(), value)]),
            ));
        }
    }
    Ok(())
}

fn opt<'a>(s: &'a Section, key: &str) -> Option<&'a str> {
    match &s.options.get(s.find_option(key)?)?.value {
        OptionValue::Str(value) => std::str::from_utf8(value).ok(),
        OptionValue::List(_) => None,
    }
}

fn exists(package: &Package, path: &str, mac: &str, phy: &str, radio: Option<&Json>) -> bool {
    package.sections.iter().any(|s| {
        if s.ty != "wifi-device" {
            return false;
        }
        if let Some(Json::Int(index)) = radio {
            if opt(s, "radio").and_then(|n| n.parse::<i64>().ok()) != Some(*index) {
                return false;
            }
        }
        opt(s, "phy") == Some(phy)
            || opt(s, "path").is_some_and(|p| p.ends_with(path))
            || (!mac.is_empty() && opt(s, "macaddr").is_some_and(|s| s.eq_ignore_ascii_case(mac)))
    })
}

fn scalar(v: Option<&Json>) -> String {
    match v {
        Some(Json::Str(s)) => s.clone(),
        Some(Json::Int(n)) => n.to_string(),
        _ => String::new(),
    }
}
fn value<'a>(item: Option<&'a Json>, key: &str) -> Option<&'a str> {
    item?.get(key)?.as_str().filter(|v| !v.is_empty())
}

/// A typed edit, not a quoted shell/UCI expression. Keep settings out of Debug.
pub(super) struct NewSection {
    pub name: String,
    pub kind: &'static str,
    pub options: Vec<(&'static str, String)>,
}
pub(super) fn defaults(
    board: &Json,
    ids: &[Identity],
    package: &Package,
) -> Result<Vec<NewSection>> {
    let wlan = board.get("wlan");
    let def = wlan.and_then(|v| v.get("defaults"));
    let ssids = def.and_then(|d| d.get("ssids"));
    let mut index = 0;
    let mut names = package
        .sections
        .iter()
        .map(|s| s.name.clone())
        .collect::<BTreeSet<_>>();
    let mut sections = vec![];
    for (name, phy) in members(wlan) {
        let Some(info) = phy.get("info") else {
            continue;
        };
        let Some(path) = value(Some(phy), "path") else {
            continue;
        };
        let Some(bands) = info.get("bands") else {
            continue;
        };
        let radios = info
            .get("radios")
            .and_then(Json::as_array)
            .unwrap_or_default();
        let fallback = [Json::Object(vec![("bands".into(), bands.clone())])];
        let entries = if radios.is_empty() {
            &fallback[..]
        } else {
            radios
        };
        for r in entries {
            let Some(channels) = r.get("bands") else {
                continue;
            };
            let Some(label) = ["60G", "6G", "5G", "2G"]
                .into_iter()
                .find(|b| channels.get(b).is_some())
            else {
                continue;
            };
            let b = bands.get(label).ok_or_else(invalid)?;
            let index_value = r.get("index");
            let mac = ids
                .iter()
                .find(|p| p.name == *name)
                .map_or("", |i| i.mac.as_str());
            if exists(package, path, mac, name, index_value) {
                continue;
            }
            while names.contains(&format!("radio{index}"))
                || names.contains(&format!("default_radio{index}"))
            {
                index += 1;
            }
            let key = format!("radio{index}");
            names.insert(key.clone());
            let mut opts = vec![("type", "mac80211".into())];
            if name
                .strip_prefix("phy")
                .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
            {
                opts.push(("path", path.into()));
            } else {
                opts.push(("phy", name.clone()));
            }
            if !radios.is_empty() {
                opts.push(("radio", scalar(index_value)));
            }
            let band = label.to_ascii_lowercase();
            let ch = channels.get(label).and_then(|c| c.get("default_channel"));
            let width = if label == "2G" {
                20
            } else {
                match b.get("max_width") {
                    Some(Json::Int(n)) => (*n).min(80),
                    _ => 20,
                }
            };
            let ht = ["eht", "he", "vht", "ht"]
                .into_iter()
                .find(|m| b.get(m) == Some(&Json::Bool(true)))
                .map_or_else(
                    || "NOHT".into(),
                    |m| format!("{}{width}", m.to_ascii_uppercase()),
                );
            let specific = ssids.and_then(|s| s.get(&band));
            let country = if def.is_some() {
                value(def, "country").unwrap_or("")
            } else if label == "6G" {
                "00"
            } else {
                ""
            };
            let defaults = if country.is_empty() && label != "2G" {
                None
            } else if value(specific, "ssid").is_some() {
                specific
            } else {
                ssids.and_then(|s| s.get("all"))
            };
            let count = scalar(specific.and_then(|d| d.get("mac_count")));
            opts.extend([
                ("band", band),
                (
                    "channel",
                    if ch.is_some() {
                        scalar(ch)
                    } else {
                        "auto".into()
                    },
                ),
                ("htmode", ht),
                ("country", country.into()),
                (
                    "num_global_macaddr",
                    if count == "0" { String::new() } else { count },
                ),
            ]);
            sections.push(NewSection {
                name: key.clone(),
                kind: "wifi-device",
                options: opts,
            });
            let encryption = if label == "6G" { "owe" } else { "none" };
            sections.push(NewSection {
                name: format!("default_{key}"),
                kind: "wifi-iface",
                options: vec![
                    ("device", key),
                    ("network", "lan".into()),
                    ("mode", "ap".into()),
                    ("ssid", value(defaults, "ssid").unwrap_or("OpenWrt").into()),
                    (
                        "encryption",
                        value(defaults, "encryption").unwrap_or(encryption).into(),
                    ),
                    ("key", value(defaults, "key").unwrap_or("").into()),
                    (
                        "disabled",
                        if defaults.is_some() {
                            "0".into()
                        } else {
                            "1".into()
                        },
                    ),
                ],
            });
        }
    }
    Ok(sections)
}

pub(super) fn apply(ctx: &mut Context<'_>, idx: usize, sections: Vec<NewSection>) -> Result<()> {
    if sections.is_empty() {
        return Ok(());
    }
    for s in sections {
        for (key, value) in std::iter::once((None, s.kind.to_owned()))
            .chain(s.options.into_iter().map(|(k, v)| (Some(k), v)))
        {
            if value.is_empty() {
                continue;
            }
            if !ops::validate_text(value.as_bytes()) {
                return Err(invalid());
            }
            let mut ptr = Ptr {
                p: Some(idx),
                section: Some(s.name.clone()),
                option: key.map(String::from),
                value: Some(value.into_bytes()),
                ..Default::default()
            };
            ops::set(ctx, &mut ptr, false).map_err(|_| invalid())?;
        }
    }
    file::commit(ctx, idx, false).map_err(|_| std::io::Error::other("UCI commit failed"))
}

fn reserve(path: &Path, until: Instant) -> Result<std::fs::File> {
    use std::fs::TryLockError;
    let lock = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    if !lock.metadata()?.is_file() {
        return Err(invalid());
    }
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::WouldBlock) => {
                std::thread::sleep(super::runtime::remaining(until)?.min(Duration::from_millis(25)))
            }
            Err(TryLockError::Error(e)) => return Err(e),
        }
    }
}

fn prepare_file(path: &Path) -> Result<()> {
    // Match [ ! -f ... ] && touch ... without reopening an existing file
    // for writing, including before cfg80211 has registered the class.
    if path.is_file() {
        return Ok(());
    }
    match OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
    {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && path.is_file() => Ok(()),
        Err(e) => Err(e),
    }
}

pub(super) fn configure() -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let _lock = reserve(Path::new("/var/run/owrt-wifi-config.lock"), deadline)?;
    let ids = Identity::all()?;
    prepare_file(Path::new("/etc/config/wireless"))?;
    if ids.is_empty() {
        // Do not synthesize defaults from a stale board or erase that
        // board while the driver is absent. Hotplug retries discovery.
        return Ok(());
    }
    let mut board = phy::board()?;
    let phys = Kernel::open(deadline)?.dump(None)?;
    if phys.len() != ids.len() {
        return Err(invalid());
    }
    let old = board.clone();
    refresh(&mut board, &ids, &phys)?;
    if board != old {
        let mut bytes = board.to_bytes();
        bytes.push(b'\n');
        replace(Path::new("/etc/board.json"), &bytes, false, 0o644, None)?;
    }
    let mut ctx = Context::new();
    let idx = file::load(&mut ctx, "wireless").map_err(|_| invalid())?;
    let edits = defaults(&board, &ids, &ctx.root[idx])?;
    apply(&mut ctx, idx, edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::ErrorKind;

    #[test]
    fn pre_module_boot_and_incomplete_hotplug_are_distinct() {
        let root = std::env::temp_dir().join(format!("wifi-class-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let sys = root.join("ieee80211");
        let uci = root.join("wireless");
        let lockfile = root.join("lock");
        let owner = reserve(&lockfile, Instant::now()).unwrap();
        assert_eq!(
            reserve(&lockfile, Instant::now()).unwrap_err().kind(),
            ErrorKind::TimedOut
        );
        assert!(Identity::scan(&sys).unwrap().is_empty());
        prepare_file(&uci).unwrap();
        fs::write(&uci, "existing").unwrap();
        prepare_file(&uci).unwrap();
        assert_eq!(fs::read(&uci).unwrap(), b"existing");
        fs::create_dir(&sys).unwrap();
        assert!(Identity::scan(&sys).unwrap().is_empty());
        fs::create_dir(sys.join("phy0")).unwrap();
        assert!(Identity::scan(&sys).is_err());
        drop(owner);
        drop(reserve(&lockfile, Instant::now()).unwrap());
        fs::remove_dir_all(&root).unwrap();
    }
}
