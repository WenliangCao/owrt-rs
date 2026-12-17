//! One UCI read per package per registration. Missing configuration is
//! different from an unreadable or malformed file. Never publish a partial
//! replacement over running instances after the latter.

use owrt_ubus::BlobBuf;
use owrt_uci::{Context, OptionValue, Section, file};
use std::io::{self, Error};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub fn load(name: &str) -> io::Result<Vec<Section>> {
    let cancelled = AtomicBool::new(false);
    let mut ctx = Context::new();
    ctx.set_io_budget(Duration::from_secs(5), &cancelled);
    let index = match file::load(&mut ctx, name) {
        Ok(index) => index,
        Err(owrt_uci::Error::NotFound) => return Ok(vec![]),
        Err(e) => {
            return Err(Error::other(format!(
                "unable to load {name}: {}",
                e.strerror()
            )));
        }
    };
    let sections = ctx.root.remove(index).sections;
    for s in &sections {
        for option in &s.options {
            let values = match &option.value {
                OptionValue::Str(v) => std::slice::from_ref(v),
                OptionValue::List(v) => v.as_slice(),
            };
            if values
                .iter()
                .any(|b| b.contains(&0) || std::str::from_utf8(b).is_err())
            {
                return Err(Error::other("invalid text in service configuration"));
            }
        }
    }
    Ok(sections)
}

pub fn get<'a>(section: Option<&'a Section>, key: &str, fallback: &'a str) -> &'a str {
    let Some(sec) = section else { return fallback };
    let Some(index) = sec.find_option(key) else {
        return fallback;
    };
    match &sec.options[index].value {
        OptionValue::Str(s) if !s.is_empty() => std::str::from_utf8(s).unwrap_or(fallback),
        _ => fallback,
    }
}

pub fn enabled(section: &Section, key: &str, default: bool) -> bool {
    match get(Some(section), key, "") {
        "on" | "1" | "true" | "yes" | "enabled" => true,
        "off" | "0" | "false" | "no" | "disabled" => false,
        _ => default,
    }
}

pub fn respawn(b: &mut BlobBuf, system: &[Section]) {
    let service = system.iter().find(|s| s.ty == "service");
    crate::wire::strings(
        b,
        "respawn",
        &[
            get(service, "respawn_threshold", "3600"),
            get(service, "respawn_timeout", "5"),
            get(service, "respawn_retry", "5"),
        ],
    );
}

/// Resolve a section exactly once against the same tuple descriptions
/// registered with procd (the quote-stripped registration is not a rule).
/// Empty and absent values use defaults; lists retain element order.
pub struct Values(Vec<(&'static str, String)>);

impl Values {
    pub fn get(&self, name: &str) -> &str {
        self.0
            .iter()
            .find(|(k, _)| *k == name)
            .map_or("", |(_, s)| s)
    }
}

impl crate::wire::Schema {
    pub fn values(&self, section: Option<&Section>) -> Option<Values> {
        use owrt_uci::validate::{Field, Kind};
        let mut settings = Vec::with_capacity(self.fields.len());
        for tuple in self.fields {
            let rule = Field::parse(tuple.as_bytes())?;
            let key = std::str::from_utf8(rule.name()).ok()?;
            let mut s = String::new();
            for item in rule.values(section) {
                let v = std::str::from_utf8(item.bytes().unwrap_or_default()).ok()?;
                let text = match item.conversion()? {
                    Kind::Bool => match v {
                        "on" | "1" | "true" | "yes" | "enabled" => "1",
                        "off" | "0" | "false" | "no" | "disabled" => "0",
                        _ => "",
                    },
                    _ => v,
                };
                if !s.is_empty() {
                    s.push(' ');
                }
                s.push_str(text);
            }
            settings.push((key, s));
        }
        Some(Values(settings))
    }
}
