//! The radio overview reuses the station list's one observation per association.
//! Never treat UCI's preferred channel or width as a measurement.
use super::{Json, Page, escape, state::Radio, text};
use crate::overview::num;
use std::fmt::Write as _;

#[derive(Default)]
pub(super) struct Signals {
    sampled: usize,
    weak: usize,
    peak: Option<i64>,
}

impl Signals {
    pub fn observe(&mut self, row: &Json, signal: i64, five_ghz: bool) {
        if sampled(signal) {
            self.sampled += 1;
            self.weak += usize::from(weak(signal));
        }
        if five_ghz {
            for key in ["rx", "tx"] {
                if let Some(rate) = row.get(key).and_then(|rate| num(rate, "rate"))
                    && rate > 0
                {
                    self.peak = self.peak.max(Some(rate));
                }
            }
        }
    }

    pub fn render(&self, p: &Page, radios: &[Radio]) -> String {
        let mut out = String::new();
        // Display the high band first on dual-band configurations, without
        // changing the order of the editable rows or omitting other radios.
        for high in [true, false] {
            for radio in radios {
                let band = band(radio);
                if (band == Some("5")) != high {
                    continue;
                }
                let name = band.map_or_else(
                    || escape(radio.id),
                    |b| format!("{b} GHz {}", p.t("Channel")),
                );
                let channel = reading(radio, "channel");
                let value = match channel {
                    Some(n) => format!("CH {n}"),
                    None if !radio.up() && text(radio.cfg, "disabled") == Some("1") => {
                        p.t("disabled")
                    }
                    None => "—".into(),
                };
                let note = match reading(radio, "noise") {
                    Some(dbm) => format!("{} {dbm} dBm", p.label("Noise", "底噪")),
                    None => escape(radio.id),
                };
                metric(&mut out, &name, &value, &note);
            }
        }
        let missing = p.label("No samples", "未采集");
        let rate = self
            .peak
            .map(|kbps| format!("{} <small>Mbps</small>", kbps as f64 / 1000.));
        metric(
            &mut out,
            p.label("5 GHz peak rate", "5G 峰值速率"),
            rate.as_deref().unwrap_or("—"),
            if rate.is_some() {
                p.label("Negotiated RX / TX", "收发协商速率")
            } else {
                missing
            },
        );
        let count = if self.sampled > 0 {
            self.weak.to_string()
        } else {
            "—".to_owned()
        };
        let note = if self.sampled > 0 {
            format!(
                "{} {} · &lt; -65 dBm",
                p.label("RSSI", "已采 RSSI"),
                self.sampled
            )
        } else {
            missing.to_owned()
        };
        metric(
            &mut out,
            p.label("Weak signals", "弱信号终端"),
            &count,
            &note,
        );
        out
    }
}

fn metric(out: &mut String, label: &str, value: &str, note: &str) {
    let _ = write!(
        out,
        "<div><span>{label}</span><strong>{value}</strong><span>{note}</span></div>"
    );
}

fn reading(radio: &Radio, key: &str) -> Option<i64> {
    if !radio.up() {
        return None;
    }
    std::iter::once(radio.info())
        .chain(radio.nets.iter().filter(|n| n.up).map(|n| n.info()))
        .filter_map(|info| num(info, key))
        .find(|n| {
            if key == "noise" {
                (-127..0).contains(n)
            } else {
                *n > 0
            }
        })
}

fn frequency_band(mhz: i64) -> Option<&'static str> {
    match mhz {
        2400..=2500 => Some("2.4"),
        4900..=5924 => Some("5"),
        5925..=7125 => Some("6"),
        _ => None,
    }
}

// A pending UCI change must never reclassify a live association.
pub(super) fn station_band(radio: &Radio, net: &super::state::Network) -> Option<&'static str> {
    num(net.info(), "frequency")
        .filter(|n| *n > 0)
        .or_else(|| reading(radio, "frequency"))
        .and_then(frequency_band)
}

pub(super) fn band(radio: &Radio) -> Option<&'static str> {
    match reading(radio, "frequency") {
        Some(mhz) => frequency_band(mhz),
        None if !radio.up() => match text(radio.cfg, "band") {
            Some("2g") => Some("2.4"),
            Some("5g") => Some("5"),
            Some("6g") => Some("6"),
            _ => None,
        },
        None => None,
    }
}

fn sampled(signal: i64) -> bool {
    (-127..0).contains(&signal)
}
fn weak(signal: i64) -> bool {
    sampled(signal) && signal < -65
}

pub(super) fn station_flags(band: Option<&str>, signal: i64) -> String {
    let level = if !sampled(signal) {
        ""
    } else if weak(signal) {
        " weak"
    } else {
        " sampled"
    };
    format!(r#" data-station="{}{level}""#, band.unwrap_or("unknown"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Theme, i18n::Catalog};
    use owrt_ubus::json::parse;

    #[test]
    fn station_filters_use_the_live_band_and_the_same_strict_threshold() {
        let cfg = parse(r#"{"band":"5g"}"#).unwrap();
        let radio = Radio {
            id: "radio0",
            cfg: &cfg,
            live: &Json::Null,
            nets: vec![],
        };
        let mut net = radio.preview("offline", &cfg);
        assert_eq!(band(&radio), Some("5"));
        assert_eq!(station_band(&radio, &net), None);
        let live = parse(r#"{"iwinfo":{"frequency":2437}}"#).unwrap();
        net.live = &live;
        assert_eq!(station_band(&radio, &net), Some("2.4"));
        assert_eq!(frequency_band(5975), Some("6"));
        assert_eq!(frequency_band(58320), None);
        assert_eq!(station_flags(None, 0), r#" data-station="unknown""#);
        assert_eq!(
            station_flags(Some("5"), -65),
            r#" data-station="5 sampled""#
        );
        assert_eq!(
            station_flags(Some("2.4"), -66),
            r#" data-station="2.4 weak""#
        );
    }

    #[test]
    fn only_report_observations_for_live_channels_and_measured_stations() {
        let page = Page {
            requested_path: super::super::PATH,
            lang: &Catalog::read("en".into()),
            theme: Theme::Auto,
            host: "Atlas",
            recovery: false,
        };
        let cfg = parse(r#"{"disabled":"1","band":"2g","channel":"11","key":"private"}"#).unwrap();
        let live =
            parse(r#"{"up":true,"iwinfo":{"channel":36,"noise":-92,"frequency":5180}}"#).unwrap();
        let radios = [
            Radio {
                id: "<a>",
                cfg: &cfg,
                live: &Json::Null,
                nets: Vec::new(),
            },
            Radio {
                id: "b",
                cfg: &cfg,
                live: &live,
                nets: Vec::new(),
            },
        ];
        let mut s = Signals::default();
        let empty = s.render(&page, &radios);
        assert!(empty.find("5 GHz Channel").unwrap() < empty.find("2.4 GHz Channel").unwrap());
        assert!(empty.contains("CH 36") && empty.contains("Noise -92 dBm"));
        assert!(empty.contains("&lt;a&gt;") && empty.contains("disabled"));
        assert!(!empty.contains("CH 11") && !empty.contains("private"));
        assert_eq!(empty.matches("No samples").count(), 2);
        let row = parse(r#"{"rx":{"rate":866700},"tx":{"rate":50000}}"#).unwrap();
        s.observe(&row, 0, false);
        assert_eq!(s.render(&page, &radios), empty);
        s.observe(&row, -65, true);
        s.observe(&Json::Null, -66, false);
        let values = s.render(&page, &radios);
        assert!(values.contains("866.7 <small>Mbps"));
        assert!(values.contains("<strong>1</strong><span>RSSI 2 · &lt; -65 dBm"));
    }
}
