//! A band's SVG scale is established when its tab is inserted. Equal
//! on-screen space separates adjacent and discontinuous 5/6 GHz channels.
use super::model::{Band, History, Plot};
use crate::{html::escape, value::Value};
use std::fmt::Write as _;

fn marker(svg: &mut String, x: f64, weight: f64, dash: u8) {
    let _ = write!(
        svg,
        r#"<line x1="{x}" y1="0" x2="{x}" y2="100%" style="stroke:black;stroke-width:{weight};stroke-dasharray:{dash}"></line>"#
    );
}

fn caption(svg: &mut String, x: f64, y: f64, percent: &str, label: &str) {
    let id = if percent == "%" {
        format!(r#" id="label_{}""#, 99 - y as i32)
    } else {
        String::new()
    };
    let _ = write!(
        svg,
        r#"<text{id} x="{x}" y="{y}{percent}" style="fill:#eee; font-size:9pt; font-family:sans-serif; text-shadow:1px 1px 1px #000">{label}</text>"#
    );
}

pub(super) struct Grid {
    offsets: Box<[Option<f64>; 256]>,
    step: f64,
    height: i32,
    scale: String,
}

impl Grid {
    pub fn build(band: Band, channels: &[i32], width: i32, height: i32) -> Self {
        let mut scale = String::new();
        for y in [25, 50, 75, 90] {
            let _ = write!(
                scale,
                r#"<line x1="0" x2="100%" y1="{y}%" y2="{y}%" style="stroke:black;stroke-width:0.1"></line>"#
            );
            caption(&mut scale, 10., f64::from(y - 1), "%", &format!("-{y} dbm"));
        }
        scale.push_str(r#"<defs><linearGradient id="GradientVerticalCenteredBlack"><stop offset="0%" stop-opacity="0"></stop><stop offset="50%" stop-opacity=".1"></stop><stop offset="100%" stop-opacity="0"></stop></linearGradient></defs>"#);
        let low = band == Band::Low;
        let columns = if low {
            channels.len() + 3
        } else {
            channels.len() * 4
        };
        let step = f64::from(width) / columns.max(1) as f64;
        let mut offsets = Box::new([None; 256]);
        let mut cursor = step;
        marker(&mut scale, cursor, 0.1, 1);
        for (index, &channel) in channels.iter().enumerate() {
            if let Some(slot) = offsets.get_mut(channel as usize) {
                *slot = Some(cursor + step);
            }
            marker(&mut scale, cursor + step, 0.1, if low { 0 } else { 3 });
            let x = if low {
                cursor + step
            } else if channel < 100 {
                cursor - step / 2.
            } else {
                cursor - step
            };
            caption(&mut scale, x + 5., 15., "", &channel.to_string());
            cursor += step;
            if !low && let Some(&next) = channels.get(index + 1) {
                // Keep the actual intervening center frequencies around gaps.
                for (mid, value) in [(false, channel + 1), (true, next - 2), (false, next - 1)] {
                    if let Some(slot) = offsets.get_mut(value as usize) {
                        *slot = Some(cursor + step);
                    }
                    let weight = if mid && next != channel + 4 { 0.5 } else { 0.1 };
                    marker(&mut scale, cursor + step, weight, u8::from(!mid));
                    cursor += step;
                }
            }
        }
        marker(&mut scale, cursor + step, 0.1, 1);
        Self {
            offsets,
            step,
            height,
            scale,
        }
    }

    pub fn offset(&self, channel: i32) -> Option<f64> {
        self.offsets.get(channel as usize).copied().flatten()
    }

    fn points(&self, channel: i32, radius: f64, top: i32) -> String {
        let Some(center) = self.offset(channel) else {
            return String::new();
        };
        let outer = self.step * radius;
        let inner = self.step * (radius - 1.);
        let height = self.height;
        format!(
            "{},{height},{},{top},{},{top},{},{height}",
            center - outer,
            center - inner,
            center + inner,
            center + outer
        )
    }

    fn plot(&self, svg: &mut String, plot: &Plot) {
        let row = &plot.data;
        let Some(x) = self.offset(row.channel) else {
            return;
        };
        let top = row.signal.saturating_mul(-4);
        let color = &plot.color;
        let alpha = if plot.stale { "opacity: 0.5;" } else { "" };
        let line = self.points(row.shape.center, row.shape.radius, top);
        let _ = write!(
            svg,
            r#"<g style="z-index:{};{alpha}"><polyline style="fill:{color}4f;stroke:{color};stroke-width:0.5" points="{line}"></polyline><text style="fill:{color};font-size:9pt;font-family:sans-serif;text-shadow:1px 1px 1px #000" x="{}" y="{}">{}</text>"#,
            row.signal.saturating_neg(),
            x - self.step,
            top.saturating_sub(2),
            escape(&plot.label)
        );
        if let Some((channel, signal)) = plot.primary {
            let primary = self.points(channel, 2., signal.saturating_mul(-4));
            let _ = write!(
                svg,
                r##"<polyline style="fill:url(#GradientVerticalCenteredBlack)" points="{primary}"></polyline>"##
            );
        }
        svg.push_str("</g>");
    }
    pub fn render(&self, local: Option<&Plot>, history: &History) -> String {
        let mut svg = self.scale.clone();
        for p in local.into_iter().chain(&history.plots) {
            self.plot(&mut svg, p)
        }
        svg
    }
}

const COLUMNS: [(&str, &str); 6] = [
    ("col-2 middle center", "Signal"),
    ("col-4 middle left", "SSID"),
    ("col-2 middle center hide-xs", "Channel"),
    ("col-3 middle left", "Channel Width"),
    ("col-2 middle left hide-xs", "Mode"),
    ("col-3 middle left hide-xs", "BSSID"),
];

pub(super) struct Table {
    headings: [String; 6],
    empty: String,
    starting: String,
    hidden: String,
    unit: String,
}

// In the original view %h is applied before the text node is created,
// so an ampersand in a name really appears as the five characters "&#38;".
fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '&' | '"' | '\'' | '<' | '>') {
            let _ = write!(out, "&amp;#{};", c as u32);
        } else {
            out.push(c)
        }
    }
    out
}

impl Table {
    pub fn new(labels: &Value) -> Self {
        let tr = |s: &str| labels.get(s).text();
        Self {
            headings: COLUMNS.map(|(_, s)| tr(s)),
            empty: tr("No data"),
            starting: tr("Starting wireless scan..."),
            hidden: tr("hidden"),
            unit: tr("dBm"),
        }
    }

    fn row(&self, out: &mut String, index: usize, p: &Plot, local: bool) {
        let n = &p.data;
        let _ = write!(out, r#"<tr class="tr cbi-rowstyle-{}">"#, index % 2 + 1);
        let icon = match n.quality {
            0 => "000-000",
            1..=24 => "000-025",
            25..=49 => "025-050",
            50..=74 => "050-075",
            _ => "075-100",
        };
        let signal = n.signal;
        let badge = format!(
            r#"<div class="ifacebadge" title="{}: {signal} {}" data-signal="{signal}"><img src="/luci-static/resources/icons/signal-{icon}.svg">{signal}&nbsp;{}</div>"#,
            self.headings[0], self.unit, self.unit
        );
        let ssid = if local {
            "Local Interface".to_owned()
        } else {
            let name = n
                .name
                .as_deref()
                .map(literal)
                .unwrap_or_else(|| format!("<em>{}</em>", self.hidden));
            format!(r#"<span style="color:{}">⬤ </span>{name}"#, p.color)
        };
        let values = [
            badge,
            ssid,
            n.channel.to_string(),
            escape(&n.shape.width),
            literal(&n.mode),
            literal(&n.id),
        ];
        for (i, value) in values.into_iter().enumerate() {
            let sort = if local && i == 1 {
                r#" data-value="{}""#
            } else {
                ""
            };
            let _ = write!(
                out,
                r#"<td class="td {}" data-title="{}"{sort}>"#,
                COLUMNS[i].0, self.headings[i]
            );
            if local {
                out.push_str(&value)
            } else {
                let style = if p.stale { "opacity:0.5" } else { "" };
                let _ = write!(out, r#"<span style="{style}">{value}</span>"#);
            }
            out.push_str("</td>");
        }
        out.push_str("</tr>");
    }

    pub fn render(&self, local: Option<&Plot>, history: &History, loaded: bool) -> String {
        let mut out = String::from(r#"<tr class="tr table-titles">"#);
        let count = history.rows.len() + usize::from(local.is_some());
        let sort = if count > 0 {
            r#" data-sortable-row="true""#
        } else {
            ""
        };
        for ((class, _), title) in COLUMNS.iter().zip(&self.headings) {
            let _ = write!(out, r#"<th class="th {class}"{sort}>{title}</th>"#);
        }
        out.push_str("</tr>");
        if count == 0 {
            out.push_str(r#"<tr class="tr placeholder"><td class="td col-2 middle center">"#);
            if loaded {
                out.push_str(&self.empty)
            } else {
                let _ = write!(out, r#"<em class="spinning">{}</em>"#, self.starting);
            }
            out.push_str("</td></tr>");
        }
        if let Some(p) = local {
            self.row(&mut out, 0, p, true)
        }
        for (i, &idx) in history.rows.iter().enumerate() {
            self.row(
                &mut out,
                i + usize::from(local.is_some()),
                &history.plots[idx],
                false,
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compressed_frequency_gaps_do_not_interpolate_unlisted_channels() {
        let grid = Grid::build(Band::Mid, &[60, 64, 100], 120, 398);
        assert_eq!(grid.offset(62), Some(40.));
        assert_eq!(grid.offset(98), Some(80.));
        assert_eq!(grid.offset(100), Some(100.));
        assert!(grid.offset(66).is_none());
        assert_eq!(grid.points(62, 2., 60), "20,398,30,60,50,60,60,398");
    }
    #[test]
    fn table_names_are_literals_not_markup() {
        assert_eq!(literal("A & <x>"), "A &amp;#38; &amp;#60;x&amp;#62;");
    }
}
