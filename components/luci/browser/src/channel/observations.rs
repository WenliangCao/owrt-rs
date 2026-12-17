//! Reduce the existing iwinfo view results to the fields used by LuCI.
//! An observation cannot borrow another tab's frequency list.
use super::{
    display::Grid,
    model::{Band, Network, Shape},
};
use crate::value::Value;

fn number(row: &Value, key: &str) -> i32 {
    row.get(key).number() as i32
}

fn shape(row: &Value, channel: i32) -> Shape {
    let mut shape = Shape::mhz(channel, 20);
    let ht = row.get("ht_operation");
    match ht.get("secondary_channel_offset").0.as_string().as_deref() {
        Some("below") => shape = Shape::mhz(channel - 2, 40),
        Some("above") => shape = Shape::mhz(channel + 2, 40),
        _ if number(&ht, "channel_width") == 2040 => {
            shape.width = "20 MHz (40 MHz Intolerant)".into()
        }
        _ => {}
    }
    let vht = row.get("vht_operation");
    let first = number(&vht, "center_freq_1");
    let second = number(&vht, "center_freq_2");
    match number(&vht, "channel_width") {
        80 => {
            shape = Shape::mhz(first, 80);
            if second != 0 {
                shape.secondary(first, second)
            }
        }
        8080 => shape = Shape::split(second),
        160 => shape = Shape::mhz(first, 160),
        _ => {}
    }
    let he = row.get("he_operation");
    match number(&he, "channel_width") {
        width @ (40 | 80) => shape = Shape::mhz(number(&he, "center_freq_1"), width),
        160 => shape = Shape::mhz(number(&he, "center_freq_2"), 160),
        _ => {}
    }
    let eht = row.get("eht_operation");
    if number(&eht, "channel_width") == 320 {
        shape = Shape::mhz(number(&eht, "center_freq_2"), 320)
    }
    shape
}

pub(super) fn local(row: &Value, grid: &Grid) -> Option<Network> {
    let channel = number(row, "channel");
    let first = number(row, "center_chan1");
    if first == 0 || grid.offset(channel).is_none() {
        return None;
    }
    let second = number(row, "center_chan2");
    let mode = row.get("htmode").0.as_string()?;
    let width = mode.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let mut shape = if second != 0 {
        Shape::split(second)
    } else {
        Shape::mhz(first, width.parse().ok()?)
    };
    shape.width = format!("{width} MHz");
    Some(Network {
        id: row.get("bssid").0.as_string()?,
        name: Some("Local Interface".into()),
        channel,
        mode: row.get("mode").raw(),
        signal: -10,
        quality: 100,
        shape,
    })
}

pub(super) fn observed(rows: &Value, band: Band, grid: &Grid) -> Vec<Network> {
    rows.get("results")
        .items()
        .filter_map(|row| {
            let channel = number(&row, "channel");
            if number(&row, "band") != i32::from(band.number()) || grid.offset(channel).is_none() {
                return None;
            }
            let max = row.get("quality_max").number();
            let value = row.get("quality").number();
            let quality = if value > 0. && max > 0. {
                (100. / max * value) as u16
            } else {
                0
            };
            Some(Network {
                id: row.get("bssid").0.as_string()?,
                name: row.get("ssid").0.as_string(),
                channel,
                mode: row.get("mode").raw(),
                signal: number(&row, "signal"),
                quality,
                shape: shape(&row, channel),
            })
        })
        .collect()
}
