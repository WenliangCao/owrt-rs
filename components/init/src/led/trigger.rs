//! Translate a configured trigger to the ordered writes understood by the
//! Linux LED class. Kernel trigger names remain extensible.
use super::{Led, name, read};
use crate::config::{enabled, get};
use owrt_uci::{OptionValue, Section};
use std::borrow::Cow;
use std::io::{self, Error};

fn value<'a>(s: &'a Section, key: &str) -> Cow<'a, str> {
    match s.find_option(key).map(|i| &s.options[i].value) {
        Some(OptionValue::List(values)) => Cow::Owned(
            values
                .iter()
                .filter_map(|v| std::str::from_utf8(v).ok())
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => Cow::Borrowed(get(Some(s), key, "")),
    }
}

fn usb_port(dev: &str) -> Option<String> {
    if let Some((bus, port)) = dev.split_once('-')
        && !bus.is_empty()
        && !port.is_empty()
        && bus.bytes().chain(port.bytes()).all(|b| b.is_ascii_digit())
    {
        return Some(format!("usb{bus}-port{port}"));
    }
    dev.contains('.').then(|| dev.replacen('.', "-port", 1))
}

fn color(s: &Section, index: &str, max: u32) -> io::Result<Option<String>> {
    let mut active = false;
    let mut levels = Vec::new();
    for name in index.split_ascii_whitespace() {
        let raw = get(Some(s), &format!("color_{name}"), "0");
        let n: u32 = raw
            .parse()
            .map_err(|_| Error::other("invalid LED color level"))?;
        active |= n != 0;
        levels.push(n.min(max).to_string());
    }
    Ok(active.then(|| levels.join(" ")))
}

impl Led {
    fn color(&self, s: &Section, label: &str) -> io::Result<()> {
        let index = self.0.join("multi_index");
        if !self.0.join("multi_intensity").try_exists()? || !index.try_exists()? {
            return Ok(());
        }
        let maximum = read(&self.0.join("max_brightness"))?
            .parse()
            .map_err(|_| Error::other("invalid maximum brightness"))?;
        if let Some(levels) = color(s, &read(&index)?, maximum)? {
            println!("setting '{label}' led color to '{levels}'");
            self.write("multi_intensity", &levels)?;
        }
        Ok(())
    }

    fn nonempty(&self, field: &str, text: &str) -> io::Result<()> {
        if !text.is_empty() {
            self.write(field, text)?;
        }
        Ok(())
    }

    pub(super) fn configure(&self, s: &Section, sysfs: &str) -> io::Result<()> {
        let label = get(Some(s), "name", sysfs);
        let setting = |key| get(Some(s), key, "");
        let trigger = name(get(Some(s), "trigger", "none"))?;
        let dev = setting("dev");
        let inverted = if enabled(s, "inverted", false) {
            "1"
        } else {
            "0"
        };
        let mode = value(s, "mode");
        let legacy = trigger == "usbdev";
        let trigger = if legacy { "usbport" } else { trigger };
        println!("setting up led {label}");
        if enabled(s, "default", false) {
            let v = setting("brightness");
            if v.is_empty() {
                self.write("brightness", &read(&self.0.join("max_brightness"))?)?;
            } else {
                self.write("brightness", v)?;
            }
        } else {
            self.write("brightness", "0")?;
        }
        self.color(s, label)?;
        if let Err(e) = self.write("trigger", trigger) {
            eprintln!("Skipping trigger '{trigger}' for led '{label}'");
            return Err(e);
        }
        match trigger {
            "heartbeat" => self.write("invert", inverted)?,
            "netdev" if !dev.is_empty() => {
                self.write("device_name", dev)?;
                for flag in mode.split_ascii_whitespace() {
                    self.optional(name(flag)?, "1")?;
                }
                self.optional("interval", get(Some(s), "interval", "50"))?;
            }
            "timer" | "oneshot" => {
                self.nonempty("delay_on", setting("delayon"))?;
                self.nonempty("delay_off", setting("delayoff"))?;
            }
            "usbport" => {
                let ports = if legacy {
                    Cow::Owned(usb_port(dev).unwrap_or_default())
                } else {
                    value(s, "port")
                };
                for port in ports.split_ascii_whitespace() {
                    self.write(&format!("ports/{}", name(port)?), "1")?;
                }
            }
            "port_state" => self.nonempty("port_state", setting("port_state"))?,
            "gpio" => {
                self.write("gpio", get(Some(s), "gpio", "0"))?;
                self.write("inverted", inverted)?;
            }
            t if t
                .strip_prefix("switch")
                .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit())) =>
            {
                self.nonempty("port_mask", setting("port_mask"))?;
                self.nonempty("speed_mask", setting("speed_mask"))?;
                self.nonempty("mode", &mode)?;
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owrt_uci::Opt;

    #[test]
    fn color_channels_follow_index_not_option_order() -> io::Result<()> {
        let s = Section {
            name: "test".into(),
            ty: "led".into(),
            anonymous: false,
            options: [("color_green", "50"), ("color_red", "1000")]
                .into_iter()
                .map(|(k, v)| Opt {
                    name: k.into(),
                    value: OptionValue::Str(v.into()),
                })
                .collect(),
        };
        assert_eq!(color(&s, "blue", 255)?, None);
        assert_eq!(color(&s, "red blue green", 255)?.unwrap(), "255 0 50");
        Ok(())
    }

    #[test]
    fn legacy_usbdev_names_cover_root_and_secondary_hubs() {
        assert_eq!(usb_port("4-1").as_deref(), Some("usb4-port1"));
        assert_eq!(usb_port("2-2.4").as_deref(), Some("2-2-port4"));
        assert_eq!(usb_port("x"), None);
        assert!(name("../other").is_err());
    }
}
