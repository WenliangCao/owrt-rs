//! The rendered selector and the POST checker share a capability graph.
//! No synthetic channel list if the driver is missing: editing an SSID
//! on a stopped radio must not reset its stored channel or width.
use super::super::{patch::Delta, values};
use super::{Json, Page, Status, escape, flag, string, text};
use crate::overview::num;
use std::fmt::Write as _;

struct Channel {
    value: String,
    title: String,
    indoors: bool,
}

struct Band {
    key: &'static str,
    title: &'static str,
    channels: Vec<Channel>,
    present: bool,
}

struct Mode {
    key: &'static str,
    label: &'static str,
    widths: Vec<(String, String)>,
    bands: Vec<usize>,
}

pub(super) struct Spectrum {
    bands: Vec<Band>,
    modes: Vec<Mode>,
}

impl Spectrum {
    pub fn new(info: &Json, host: &Json, raw: &[Json]) -> Self {
        let mut bands = Vec::new();
        for (number, key, title) in [
            (2, "2g", "2.4 GHz"),
            (5, "5g", "5 GHz"),
            (6, "6g", "6 GHz"),
            (60, "60g", "60 GHz"),
        ] {
            let mut channels = Vec::new();
            if number != 60 && flag(host, "acs") {
                channels.push(Channel {
                    value: "auto".into(),
                    title: "auto".into(),
                    indoors: false,
                });
            }
            let mut count = channels.len();
            for freq in raw.iter().filter(|c| num(c, "band") == Some(number)) {
                let (Some(channel), Some(mhz)) = (num(freq, "channel"), num(freq, "mhz")) else {
                    continue;
                };
                count += 1;
                if flag(freq, "restricted") && flag(freq, "no_ir") {
                    continue;
                }
                channels.push(Channel {
                    value: channel.to_string(),
                    title: format!("{channel} ({mhz} Mhz)"),
                    indoors: flag(freq, "no_outdoor"),
                });
            }
            bands.push(Band {
                key,
                title,
                channels,
                present: count > usize::from(number != 60),
            });
        }
        let hw = values(info, "hwmodes");
        let ht = values(info, "htmodes");
        let mut modes = Vec::new();
        for (key, label, prefix, max) in [
            ("", "Legacy", "", 0),
            ("n", "N", "HT", 40),
            ("ac", "AC", "VHT", 160),
            ("ax", "AX", "HE", 160),
            ("be", "BE", "EHT", 320),
        ] {
            if !match key {
                "" => {
                    info.get("hwmodes").and_then(Json::as_array).is_none()
                        || hw.iter().any(|&v| matches!(v, "a" | "b" | "g"))
                }
                "n" => hw.contains(&key),
                _ => hw.contains(&key) && flag(host, &format!("11{key}")),
            } {
                continue;
            }
            let supported = bands
                .iter()
                .enumerate()
                .filter_map(|(i, band)| {
                    let show = match key {
                        "ac" => band.key == "5g",
                        "n" => i < 2 && band.present,
                        "" => i != 2 && band.present,
                        _ => i != 3 && band.present,
                    };
                    show.then_some(i)
                })
                .collect();
            let widths = if max == 0 {
                vec![(String::new(), "-".into())]
            } else {
                [20, 40, 80, 160, 320]
                    .into_iter()
                    .filter_map(|mhz| {
                        let id = format!("{prefix}{mhz}");
                        (mhz <= max && ht.contains(&id.as_str()))
                            .then(|| (id, format!("{mhz} MHz")))
                    })
                    .collect()
            };
            modes.push(Mode {
                key,
                label,
                widths,
                bands: supported,
            });
        }
        Self { bands, modes }
    }

    pub fn render(&self, out: &mut String, p: &Page, row: &Json, d: &str) {
        let width = text(row, "htmode").unwrap_or("");
        let mode = if width.starts_with("EHT") {
            "be"
        } else if width.starts_with("HE") {
            "ax"
        } else if width.starts_with("VHT") {
            "ac"
        } else if width.starts_with("HT") {
            "n"
        } else {
            ""
        };
        let band = text(row, "hwmode")
            .map(|v| if v.contains('a') { "5g" } else { "2g" })
            .or_else(|| text(row, "band"))
            .unwrap_or("");
        let _ = write!(
            out,
            r#"<div><div class="restricted_channel" style="display:none"><div class="cbi-button alert-message warning disabled">{}</div></div>"#,
            p.t("Indoor Only Channel Selected")
        );
        for (class, name, current) in [
            ("mode", "Mode", mode),
            ("band", "Band", band),
            ("channel", "Channel", text(row, "channel").unwrap_or("")),
            ("htmode", "Width", width),
        ] {
            let _ = write!(
                out,
                r#"<label style="float:left; margin-right:3px">{}<br><select class="{class}" style="width:auto" data-initial="{}"{d}>"#,
                p.t(name),
                escape(current)
            );
            if class == "mode" {
                for mode in &self.modes {
                    let _ = write!(
                        out,
                        r#"<option value="{}">{}</option>"#,
                        mode.key, mode.label
                    );
                }
            }
            out.push_str("</select></label>");
        }
        out.push_str(r#"<br style="clear:left">"#);
        for mode in &self.modes {
            let _ = write!(out, r#"<template data-band="{}">"#, mode.key);
            for &i in &mode.bands {
                let band = &self.bands[i];
                let _ = write!(
                    out,
                    r#"<option value="{}">{}</option>"#,
                    band.key, band.title
                );
            }
            let _ = write!(out, r#"</template><template data-htmode="{}">"#, mode.key);
            for (id, label) in &mode.widths {
                let _ = write!(out, r#"<option value="{id}">{label}</option>"#);
            }
            out.push_str("</template>");
        }
        for band in &self.bands {
            let _ = write!(out, r#"<template data-channel="{}">"#, band.key);
            for chan in &band.channels {
                let restricted = if chan.indoors { " data-indoor" } else { "" };
                let _ = write!(
                    out,
                    r#"<option value="{}"{restricted}>{}</option>"#,
                    chan.value, chan.title
                );
            }
            out.push_str("</template>");
        }
        out.push_str("</div>");
    }

    pub fn plan(&self, row: &Json, form: &Json, delta: &mut Delta) -> Result<(), Status> {
        let read = |k| text(form, k).ok_or(Status::Bad);
        let (mode, band, chan, width) = (
            read("_mode")?,
            read("band")?,
            read("channel")?,
            read("htmode")?,
        );
        if band.is_empty()
            && chan.is_empty()
            && width.is_empty()
            && self.modes.iter().all(|m| m.bands.is_empty())
        {
            return Ok(());
        }
        let mode = self
            .modes
            .iter()
            .find(|m| m.key == mode)
            .ok_or(Status::Bad)?;
        let band = mode
            .bands
            .iter()
            .map(|&i| &self.bands[i])
            .find(|b| b.key == band)
            .ok_or(Status::Bad)?;
        if !mode.widths.iter().any(|(w, _)| w == width)
            || !band.channels.iter().any(|c| c.value == chan)
        {
            return Err(Status::Bad);
        }
        let (key, value) = if row.get("hwmode").is_some() {
            ("hwmode", if band.key == "2g" { "11g" } else { "11a" })
        } else {
            ("band", band.key)
        };
        for (key, val) in [("htmode", width), (key, value), ("channel", chan)] {
            delta.change(key, row.get(key), (!val.is_empty()).then(|| string(val)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::object;
    #[test]
    fn an_unavailable_radio_neither_resets_nor_accepts_a_channel() {
        let spectrum = Spectrum::new(&Json::Null, &Json::Null, &[]);
        let row = object([
            ("band", string("5g")),
            ("channel", string("40")),
            ("htmode", string("HE80")),
        ]);
        for (band, chan, width, ok) in [
            ("", "", "", true),
            ("", "40", "", false),
            ("5g", "40", "HE80", false),
        ] {
            let values = object([
                ("_mode", string("")),
                ("band", string(band)),
                ("channel", string(chan)),
                ("htmode", string(width)),
            ]);
            let mut delta = Delta::default();
            assert_eq!(spectrum.plan(&row, &values, &mut delta).is_ok(), ok);
            assert!(delta.set.is_empty() && delta.remove.is_empty());
        }
    }
    #[test]
    fn channels_are_validated_in_the_chosen_mode_and_band() {
        let hw = object([
            ("hwmodes", Json::Array(vec![string("g"), string("ax")])),
            ("htmodes", Json::Array(vec![string("HE20")])),
        ]);
        let host = object([("11ax", Json::Bool(true)), ("acs", Json::Bool(true))]);
        let freq = |id, blocked| {
            object([
                ("band", Json::Int(2)),
                ("mhz", Json::Int(2407 + 5 * id)),
                ("channel", Json::Int(id)),
                ("restricted", Json::Bool(true)),
                ("no_ir", Json::Bool(blocked)),
            ])
        };
        let spectrum = Spectrum::new(&hw, &host, &[freq(1, false), freq(2, true)]);
        let ok = |mode: &str, band: &str, channel: &str, width: &str| {
            let row = object([("hwmode", string("11g"))]);
            let values = object([
                ("_mode", string(mode)),
                ("band", string(band)),
                ("channel", string(channel)),
                ("htmode", string(width)),
            ]);
            let mut delta = Delta::default();
            let allowed = spectrum.plan(&row, &values, &mut delta).is_ok();
            assert!(
                delta
                    .set
                    .iter()
                    .all(|(k, _)| k == "channel" || k == "htmode")
            );
            if allowed && !width.is_empty() {
                assert_eq!(
                    delta.set,
                    [
                        ("htmode".into(), string(width)),
                        ("channel".into(), string(channel))
                    ]
                );
            } else if !allowed {
                assert!(delta.set.is_empty() && delta.remove.is_empty());
            }
            allowed
        };
        assert!(ok("ax", "2g", "1", "HE20"));
        assert!(ok("", "2g", "auto", ""));
        assert!(!ok("ax", "2g", "2", "HE20"));
        assert!(!ok("ax", "2g", "1", "HE40"));
        assert!(!ok("ax", "5g", "1", "HE20"));
        assert!(!ok("", "2g", "1", "HE20"));
    }
}
