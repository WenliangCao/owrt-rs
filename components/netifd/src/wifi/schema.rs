//! OpenWrt wireless schemas are NOT validate_data expressions. Preserve the
//! two conversions: schema types project UCI values in netifd; defaults,
//! aliases and constraints apply only inside a setup, never to status.
use super::{invalid, read, Result};
use crate::wireless::{self, Handler, Projected};
use owrt_ubus::json::{self, Json};
use std::collections::BTreeMap;
use std::path::Path;

pub(super) const MAC80211: &str = "/lib/netifd/wireless/mac80211.sh";
pub(super) const STOCK: &str = "/etc/owrt-wireless-stock";

// Drift detection on trusted local files, NOT cryptographic authentication.
// Release inputs are pinned separately with SHA-256 by the image builder.
const PROFILE: &[(&str, &str)] = &[
    ("/sbin/wifi", "53bcc62d36db3ba5d9ecaabcbe50f523"),
    (MAC80211, "8206d4d737716199d6406eb175e9f84e"),
    (
        "/usr/share/ucode/wifi/ap.uc",
        "aae17bb9a3035b8b53d03afe714e677a",
    ),
    (
        "/usr/share/ucode/wifi/common.uc",
        "cfaed9dbcd4bcbb5c7582cede2d3ccab",
    ),
    (
        "/usr/share/ucode/wifi/hostapd.uc",
        "bb573d717253414d6e3af7c870da80b8",
    ),
    (
        "/usr/share/ucode/wifi/iface.uc",
        "68a380176e84a59acc742869bad476d0",
    ),
    (
        "/usr/share/ucode/wifi/netifd.uc",
        "c838ba634d61d30710a36f57470d1a5f",
    ),
    (
        "/usr/share/ucode/wifi/supplicant.uc",
        "587d6a32cf30e9772eae6a15e0e503cf",
    ),
    (
        "/usr/share/ucode/wifi/utils.uc",
        "a2be31d28c34ab26bf6b59c8ba9a953c",
    ),
    (
        "/usr/share/ucode/wifi/validate.uc",
        "242e72352161d266295a3c9041a6407a",
    ),
    (
        "/usr/share/hostap/common.uc",
        "a6f4c155b0d62e495332db1004114b26",
    ),
    (
        "/usr/share/hostap/wdev.uc",
        "5ed95e1eda12fdbbd0879baa712fb457",
    ),
];

pub(super) fn pinned(root: &Path, path: &str, fingerprint: &str) -> Option<String> {
    let path = root.join(path.trim_start_matches('/'));
    let bytes = read(&path).ok()?;
    (hash(&bytes) == fingerprint).then_some(bytes)
}

pub(super) fn hash(value: &str) -> String {
    hex(&owrt_ubus::digest::md5(value.as_bytes()))
}

pub(super) fn hex(value: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut result = String::with_capacity(2 * value.len());
    for byte in value {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

pub(super) fn stock() -> bool {
    Path::new(STOCK).try_exists().unwrap_or(true)
}

/// Compact on purpose: schema descriptions are discarded when each file is
/// parsed. The schema itself is not cached in the long-lived daemon.
pub(super) struct Schemas {
    pub release7: bool,
    pub device: Schema,
    pub iface: Schema,
    pub station: Schema,
    vlan: Schema,
}

impl Schemas {
    pub fn qualified(root: &Path) -> Option<Self> {
        let schema = Self::open(root)?;
        for &(path, original) in PROFILE {
            let digest = match (schema.release7, path) {
                (true, MAC80211) => "cc413d0e77d46ac10d2c818b1d8bf07a",
                (true, "/usr/share/ucode/wifi/hostapd.uc") => "e254d10100f21261000d07b627b9eecd",
                (true, "/usr/share/ucode/wifi/supplicant.uc") => "6705e6e5b45cc59d5bd7cc0a7f7d9229",
                (true, "/usr/share/ucode/wifi/utils.uc") => "bf5196673b36edc6f1b4b3d5624a00f0",
                _ => original,
            };
            pinned(root, path, digest)?;
        }
        Some(schema)
    }
    pub fn open(root: &Path) -> Option<Self> {
        let parse = |kind, fingerprint| {
            let path = format!("/usr/share/schema/wireless.wifi-{kind}.json");
            Schema::parse(&pinned(root, &path, fingerprint)?)
        };
        // The device schema identifies the family. All remaining scripts
        // must match that family as a set; mixed installations fail closed.
        let dev = read(&root.join("usr/share/schema/wireless.wifi-device.json")).ok()?;
        let release7 = match hash(&dev).as_str() {
            "56d6175c02fbeec5b431f3670c3e9a42" => false,
            "e7b4c5710383e933d9ccc0aeb03eca81" => true,
            _ => return None,
        };
        Some(Self {
            release7,
            device: Schema::parse(&dev)?,
            iface: parse("iface", "60a07df1cf3a876428aa6eb48133a81e")?,
            station: parse("station", "036b107d7a97008c2dbb38538d6233e1")?,
            vlan: parse("vlan", "153fba1a46a2a20c187c44ab64c0b83d")?,
        })
    }

    pub fn handler(&self) -> Handler {
        let mut h = Handler {
            name: "mac80211".into(),
            script: MAC80211.into(),
            ..Default::default()
        };
        for (kind, schema) in [
            ("device", &self.device),
            ("iface", &self.iface),
            ("station", &self.station),
            ("vlan", &self.vlan),
        ] {
            let (attrs, validators) = wireless::merge_attrs(kind, &schema.attrs);
            h.attrs.push((kind.into(), attrs));
            h.validate.push((kind.into(), validators));
        }
        h
    }
}

pub(super) fn discover(path: &Path) -> Option<Handler> {
    if path != Path::new(MAC80211) || stock() {
        return None;
    }
    Some(Schemas::qualified(Path::new("/"))?.handler())
}

pub(super) struct Schema {
    attrs: wireless::Attrs,
    aliases: Vec<(String, String)>,
    defaults: Vec<(String, Json)>,
    rules: BTreeMap<String, Rule>,
}

struct Rule {
    ty: u32,
    min: Option<f64>,
    max: Option<f64>,
    choices: Vec<Json>,
    items: Option<Box<Rule>>,
}

fn kind(schema: &Json) -> Option<u32> {
    Some(match schema.get("type")?.as_str()? {
        "array" => wireless::TYPE_ARRAY,
        "boolean" => wireless::TYPE_BOOL,
        "number" => wireless::TYPE_INT,
        "string" => wireless::TYPE_STRING,
        _ => return None,
    })
}

fn numeric(value: &Json) -> Option<f64> {
    match value {
        Json::Int(v) => Some(*v as f64),
        Json::Float(v) if v.is_finite() => Some(*v),
        Json::Bool(v) => Some(if *v { 1.0 } else { 0.0 }),
        Json::Null => Some(0.0),
        Json::Str(v) => match wireless::number(v) {
            Projected::Int(n) => Some(n as f64),
            Projected::Float(n) if n.is_finite() => Some(n),
            _ => None,
        },
        _ => None,
    }
}

impl Rule {
    fn parse(data: &Json) -> Option<Self> {
        // validate.uc tests the bound for truth, not mere presence.
        let bound = |key| data.get(key).and_then(numeric).filter(|v| *v != 0.0);
        Some(Self {
            ty: kind(data)?,
            min: bound("minimum"),
            max: bound("maximum"),
            choices: data
                .get("enum")
                .and_then(Json::as_array)
                .unwrap_or_default()
                .to_vec(),
            items: data.get("items").and_then(Self::parse).map(Box::new),
        })
    }

    fn validate(&self, value: &mut Json) -> Result<()> {
        match self.ty {
            wireless::TYPE_ARRAY => {
                if !matches!(value, Json::Array(_)) {
                    *value = Json::Array(vec![std::mem::replace(value, Json::Null)]);
                }
                if let (Some(rule), Json::Array(items)) = (&self.items, &mut *value) {
                    for item in items {
                        rule.validate(item)?;
                    }
                }
            }
            wireless::TYPE_BOOL => *value = Json::Bool(numeric(value).is_some_and(|n| n != 0.0)),
            wireless::TYPE_INT => {
                let n = numeric(value).ok_or_else(invalid)?;
                if self.min.is_some_and(|v| n < v) || self.max.is_some_and(|v| n > v) {
                    return Err(invalid());
                }
                if !matches!(value, Json::Int(_)) {
                    *value = if n.fract() == 0.0 && n.abs() <= (1u64 << 53) as f64 {
                        Json::Int(n as i64)
                    } else {
                        Json::Float(n)
                    };
                }
            }
            _ => {}
        }
        if !self.choices.is_empty() && !self.choices.contains(value) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Schema {
    fn parse(text: &str) -> Option<Self> {
        let data = json::parse(text).ok()?;
        let props = data.get("properties")?;
        let Json::Object(properties) = props else {
            return None;
        };
        let mut schema = Self {
            attrs: Vec::with_capacity(properties.len()),
            aliases: vec![],
            defaults: vec![],
            rules: BTreeMap::new(),
        };
        for (name, item) in properties {
            let ty = if item.get("type")?.as_str()? == "alias" {
                let target = item.get("default")?.as_str()?;
                schema.aliases.push((name.clone(), target.into()));
                kind(props.get(target)?)?
            } else {
                let rule = Rule::parse(item)?;
                let ty = rule.ty;
                schema.rules.insert(name.clone(), rule);
                if let Some(value) = item.get("default") {
                    schema.defaults.push((name.clone(), value.clone()));
                }
                ty
            };
            schema.attrs.push((name.clone(), ty));
        }
        Some(schema)
    }

    pub fn validate(&self, fields: &mut Fields) -> Result<()> {
        for (alias, name) in &self.aliases {
            if let Some(value) = fields.0.remove(alias) {
                fields.put(name, value);
            }
        }
        for (name, value) in &self.defaults {
            if !fields.has(name) {
                fields.put(name, value.clone());
            }
        }
        for (k, v) in &mut fields.0 {
            if let Some(rule) = self.rules.get(k) {
                rule.validate(v)?;
            }
        }
        Ok(())
    }
}

/// Schema extension fields are deliberately not given Debug: they can contain
/// credentials. Only the authenticated, fixed wpad field lists can emit them.
#[derive(Clone, Default)]
pub(super) struct Fields(BTreeMap<String, Json>);

impl Fields {
    pub fn from_parameters(input: &wireless::Parameters) -> Self {
        Self(
            input
                .0
                .iter()
                .map(|(key, value)| {
                    let v = match value {
                        Projected::Str(v) => Json::Str(v.clone()),
                        Projected::Bool(v) => Json::Bool(*v),
                        Projected::Int(v) => Json::Int(*v),
                        Projected::Float(n) if n.is_nan() => Json::Str("NaN".into()),
                        Projected::Float(n) => Json::Float(*n),
                        Projected::Undefined => Json::Null,
                        Projected::Array(v) => {
                            Json::Array(v.iter().cloned().map(Json::Str).collect())
                        }
                    };
                    (key.clone(), v)
                })
                .collect(),
        )
    }

    #[cfg(test)]
    pub fn parse(value: &Json) -> Result<Self> {
        let Json::Object(items) = value else {
            return Err(invalid());
        };
        Ok(Self(items.iter().cloned().collect()))
    }
    pub fn get(&self, key: &str) -> Option<&Json> {
        self.0.get(key).filter(|v| !matches!(v, Json::Null))
    }
    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
    pub fn text(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Json::as_str)
    }
    pub fn string(&self, key: &str) -> &str {
        self.text(key).unwrap_or_default()
    }
    pub fn number(&self, key: &str) -> i64 {
        self.get(key).and_then(numeric).unwrap_or_default() as i64
    }
    pub fn enabled(&self, key: &str) -> bool {
        match self.get(key) {
            Some(Json::Str(s)) => !s.is_empty(),
            Some(Json::Array(_) | Json::Object(_)) => true,
            Some(v) => numeric(v).is_some_and(|n| n != 0.0),
            None => false,
        }
    }
    pub fn list(&self, key: &str) -> &[Json] {
        self.get(key).and_then(Json::as_array).unwrap_or_default()
    }
    pub fn strings(&self, key: &str) -> impl Iterator<Item = &str> {
        self.list(key).iter().filter_map(Json::as_str)
    }
    pub fn put(&mut self, key: &str, value: Json) {
        self.0.insert(key.into(), value);
    }
    pub fn remove(&mut self, key: &str) {
        self.0.remove(key);
    }
    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        self.put(key, Json::Str(value.into()));
    }
    pub fn int(&mut self, key: &str, value: i64) {
        self.put(key, Json::Int(value));
    }
    pub fn flag(&mut self, key: &str, value: bool) {
        self.put(key, Json::Bool(value));
    }
    pub fn default_int(&mut self, key: &str, value: i64) {
        if !self.has(key) {
            self.int(key, value);
        }
    }
    pub fn default_str(&mut self, key: &str, value: &str) {
        if !self.has(key) {
            self.set(key, value);
        }
    }
    pub fn copy(&mut self, key: &str, other: &str) {
        if let Some(v) = self.get(other) {
            self.put(key, v.clone());
        }
    }
    pub fn join(&self, key: &str, sep: &str) -> String {
        self.strings(key).collect::<Vec<_>>().join(sep)
    }
}

#[cfg(test)]
impl Schemas {
    /// The reference image ships the old shebang. Match the installer,
    /// then verify each runtime trust input can veto dispatch independently.
    pub(super) fn profile_drift(release: &Path) {
        use std::fs;
        let temp = std::env::temp_dir().join(format!("wifi-profile-{}", std::process::id()));
        fs::create_dir(&temp).unwrap();
        let mut files = vec![];
        for name in PROFILE.iter().map(|(path, _)| *path).chain([
            "/usr/share/schema/wireless.wifi-device.json",
            "/usr/share/schema/wireless.wifi-iface.json",
            "/usr/share/schema/wireless.wifi-station.json",
            "/usr/share/schema/wireless.wifi-vlan.json",
        ]) {
            let path = name.trim_start_matches('/');
            let target = temp.join(path);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(release.join(path), &target).unwrap();
            files.push(target);
        }
        assert!(Schemas::qualified(&temp).is_none());
        let script = temp.join("sbin/wifi");
        let body = fs::read_to_string(&script).unwrap();
        let body = body.strip_prefix("#!/bin/sh\n").unwrap();
        fs::write(&script, format!("#!/sbin/netifd --wifi\n{body}")).unwrap();
        assert!(Schemas::qualified(&temp).is_some());
        assert_eq!(files.len(), 16);
        for p in &files {
            let bytes = fs::read(p).unwrap();
            fs::write(p, b"modified\n").unwrap();
            assert!(
                Schemas::qualified(&temp).is_none(),
                "accepted {}",
                p.display()
            );
            fs::write(p, bytes).unwrap();
        }
        assert!(Schemas::qualified(&temp).is_some());
        fs::remove_dir_all(&temp).unwrap();
    }
}

#[cfg(test)]
impl Schemas {
    pub fn replay(&self, rows: &Json) -> usize {
        let mut errors = 0;
        for row in rows.as_array().unwrap() {
            let kind = row.get("kind").unwrap().as_str().unwrap();
            let schema = match kind {
                "device" => &self.device,
                "iface" => &self.iface,
                "vlan" => &self.vlan,
                "station" => &self.station,
                _ => panic!(),
            };
            let mut fields = Fields::parse(row.get("fields").unwrap()).unwrap();
            let expected = row.get("result").unwrap();
            let ok = match schema.validate(&mut fields) {
                Err(_) => expected == &Json::Null,
                Ok(()) => {
                    if let Some(key) = row.get("key").and_then(Json::as_str) {
                        let target = row.get("target").unwrap().as_str().unwrap();
                        fields.0.retain(|name, _| name == key || name == target);
                    }
                    Fields::parse(expected).is_ok_and(|v| v.0 == fields.0)
                }
            };
            if !ok {
                errors += 1;
                if errors <= 12 {
                    eprintln!("validator mismatch: {}", row.to_compact());
                }
            }
        }
        errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_override_targets_before_defaults_and_bounds_are_truthy() {
        let schema = Schema::parse(
            r#"{"properties":{
            "old":{"type":"alias","default":"count"},
            "count":{"type":"number","minimum":0,"maximum":8,"default":4},
            "list":{"type":"array","items":{"type":"string","enum":["yes","no"]}},
            "on":{"type":"boolean","default":true}}}"#,
        )
        .unwrap();
        let mut values = Fields::parse(
            &json::parse(r#"{"old":"-1","count":1,"list":"yes","z":"kept"}"#).unwrap(),
        )
        .unwrap();
        schema.validate(&mut values).unwrap();
        assert_eq!(values.number("count"), -1);
        assert!(values.enabled("on"));
        assert!(!values.has("old"));
        assert_eq!(values.string("z"), "kept");
        assert_eq!(values.list("list"), &[Json::Str("yes".into())]);
        values.int("count", 9);
        assert!(schema.validate(&mut values).is_err());
        values.int("count", 1);
        values.set("list", "unknown");
        assert!(schema.validate(&mut values).is_err());
    }
}
