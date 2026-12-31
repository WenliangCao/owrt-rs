//! Numbers and small charts as markup. Pure: the same text in tests.

use super::state::{Point, Series};
use std::fmt::Write as _;

fn scaled(mut value: f64, base: f64, units: &[&'static str]) -> (String, &'static str) {
    let mut unit = 0;
    while value >= base * 0.9995 && unit + 1 < units.len() {
        value /= base;
        unit += 1;
    }
    let digits = if unit == 0 || value >= 99.95 {
        0
    } else if value >= 9.995 {
        1
    } else {
        2
    };
    (format!("{value:.digits$}"), units[unit])
}

/// Bits per second, split so that the unit can be set smaller.
pub fn rate(bits: f64) -> (String, &'static str) {
    scaled(bits.max(0.), 1000., &["bps", "Kbps", "Mbps", "Gbps"])
}

pub fn bitrate(bits: f64) -> String {
    let (value, unit) = rate(bits);
    format!("{value} {unit}")
}

/// The compact form for tables: `13.2M`.
pub fn short(bits: f64) -> String {
    let (value, unit) = scaled(bits.max(0.), 1000., &["b", "K", "M", "G"]);
    format!("{value}{unit}")
}

pub fn bytes(count: f64) -> String {
    let (value, unit) = scaled(count.max(0.), 1024., &["B", "KB", "MB", "GB", "TB"]);
    format!("{value} {unit}")
}

/// A number for a narrow cell: exact while it fits, then `1.01M`.
pub fn tally(value: f64) -> String {
    if value < 100_000. {
        count(value)
    } else {
        short(value)
    }
}

pub fn count(value: f64) -> String {
    let digits = format!("{value:.0}");
    let mut out = String::new();
    for (n, c) in digits.chars().enumerate() {
        if n > 0 && (digits.len() - n).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A round number at or above the peak, so the axis does not jump each poll.
pub fn ceiling(peak: f64) -> f64 {
    let peak = peak.max(100_000.);
    let power = 10f64.powf(peak.log10().floor());
    for step in [1., 2., 5., 10.] {
        if peak <= step * power {
            return step * power;
        }
    }
    10. * power
}

fn curve(points: &[(f64, f64)]) -> String {
    let mut path = String::new();
    for (n, (x, y)) in points.iter().enumerate() {
        if n == 0 {
            let _ = write!(path, "M{x:.1} {y:.1}");
        } else {
            // Horizontal tangents: a smooth line which never overshoots a sample.
            let (a, b) = points[n - 1];
            let mid = (a + x) / 2.;
            let _ = write!(path, "C{mid:.1} {b:.1} {mid:.1} {y:.1} {x:.1} {y:.1}");
        }
    }
    path
}

fn area(points: &[(f64, f64)], base: f64) -> String {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return String::new();
    };
    format!(
        "{}L{:.1} {base:.1}L{:.1} {base:.1}Z",
        curve(points),
        last.0,
        first.0
    )
}

/// How much time a chart spans: one minute at first, so that a page just
/// opened is not an empty frame, then up to five as samples arrive.
pub fn span(series: Option<&Series>) -> f64 {
    let Some(series) = series else { return 60. };
    let first = series.points().next().map_or(0., |p| p.at);
    (series.last().at - first).clamp(60., 300.)
}

/// The part of the series inside the window which ends at its last sample.
pub fn window(series: &Series, seconds: f64) -> Vec<Point> {
    let end = series.last().at;
    series
        .points()
        .filter(|p| p.at >= end - seconds)
        .copied()
        .collect()
}

fn clock(seconds: f64, precise: bool) -> String {
    // Resolve the offset at the tick, since one chart can cross a DST change.
    #[cfg(target_arch = "wasm32")]
    let seconds = {
        let date = js_sys::Date::new(&(seconds * 1000.).into());
        seconds - date.get_timezone_offset() * 60.
    };
    let t = (seconds.floor() as i64).rem_euclid(86400);
    let mut hhmm = format!("{:02}:{:02}", t / 3600, t / 60 % 60);
    if precise {
        let _ = write!(hhmm, ":{:02}", t % 60);
    }
    hhmm
}

pub fn sample_time(time: Option<f64>, age: f64) -> String {
    time.map_or_else(|| format!("−{age:.0}s"), |v| clock(v - age, true))
}

pub fn time_axis(time: Option<f64>, span: f64, steps: i32, now: &str) -> String {
    let mut out = String::from(r#"<div class="dk-ft">"#);
    for i in (1..=steps).rev() {
        let age = span * f64::from(i) / f64::from(steps);
        let value = time.map_or_else(|| format!("−{age:.0}s"), |v| clock(v - age, span < 240.));
        let _ = write!(out, "<span>{value}</span>");
    }
    let _ = write!(out, "<span>{now}</span></div>");
    out
}

pub fn peak(points: &[Point]) -> Point {
    points.iter().fold(Point::default(), |p, s| Point {
        up: p.up.max(s.up),
        down: p.down.max(s.down),
        ..Point::default()
    })
}

/// One visible bar spans a range of measured points on a narrow screen.
/// Keep the two peaks separately, even when they occurred at different times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub first: f64,
    pub point: Point,
    pub x: f64,
}

#[derive(Default)]
pub struct RatePlot {
    columns: Vec<Option<Reading>>,
    stroke: usize,
    end: f64,
}

impl RatePlot {
    pub fn new<'a>(
        points: impl Iterator<Item = &'a Point>,
        end: f64,
        span: f64,
        width: i32,
    ) -> Self {
        // Reserve at least two pixels of ink and a pixel of space. While the
        // window fills, widen each stroke without inventing extra samples.
        let width = width.max(1) as usize;
        let capacity = (width + 1) / 3;
        let points: Vec<_> = points.filter(|p| end - p.at <= span).collect();
        // Router samples arrive every two seconds. Page-only counters have
        // a different cadence, so infer it from actual consecutive samples.
        let mut gaps: Vec<_> = points
            .windows(2)
            .map(|pair| pair[1].at - pair[0].at)
            .collect();
        gaps.sort_unstable_by(f64::total_cmp);
        let period = gaps
            .get(gaps.len() / 2)
            .copied()
            .unwrap_or(f64::from(super::LIVE) / 1000.)
            .round()
            .clamp(1., 3.);
        let samples = (span / period).round() as usize + 1;
        let count = capacity.min(samples).max(1);
        let stroke = (width * 2 / (3 * count)).clamp(2, 16);
        let mut columns = vec![None; count];
        for &point in points {
            let position = (1. - (end - point.at) / span).clamp(0., 1.);
            let index = (position * (count - 1) as f64).round() as usize;
            let entry = columns[index].get_or_insert(Reading {
                first: point.at,
                point,
                x: (index as f64 + 0.5) / count as f64,
            });
            entry.point.up = entry.point.up.max(point.up);
            entry.point.down = entry.point.down.max(point.down);
            entry.point.at = point.at;
        }
        Self {
            columns,
            stroke,
            end,
        }
    }

    pub fn advance(&self, previous: &Self, span: f64) -> f64 {
        let seconds = self.end - previous.end;
        if previous.columns.len() != self.columns.len()
            || !(0.0..=6.).contains(&seconds)
            || span < 60.
        {
            return 0.;
        }
        100. * seconds / span
    }

    pub fn reading(&self, ratio: f64) -> Option<Reading> {
        let count = self.columns.len();
        let index = (ratio * count as f64) as usize;
        *self.columns.get(index.min(count.checked_sub(1)?))?
    }

    /// The square root scale is common to upload and download.
    pub fn paths(&self, reverse: bool) -> String {
        let bars = self.columns.iter().flatten();
        let peak = bars.clone().fold(10_000_f64, |max, bar| {
            max.max(bar.point.up).max(bar.point.down)
        });
        let height = |value: f64| ((value / peak).sqrt() * 106.).max(2.);
        let mut above = String::new();
        let mut below = String::new();
        for bar in bars {
            let x = bar.x * 1000.;
            let p = bar.point;
            let (up, down) = if reverse {
                (p.down, p.up)
            } else {
                (p.up, p.down)
            };
            if up > 0. {
                let _ = write!(above, "M{x:.2} 110v-{:.1}", height(up));
            }
            if down > 0. {
                let _ = write!(below, "M{x:.2} 114v{:.1}", height(down));
            }
        }
        let stroke = self.stroke;
        format!(
            r#"<path class="up" stroke-width="{stroke}" d="{above}"/><path class="down" stroke-width="{stroke}" d="{below}"/>"#
        )
    }
}

/// Measure the mounted SVG before binning. Its paths and the hover readout
/// are both owned by RatePlot, so DOM merging can leave the group alone.
pub fn throughput(seconds: f64, key: &str, label: &str, reverse: bool) -> String {
    let flip = if reverse { " data-reverse" } else { "" };
    format!(
        r#"<div class="dk-chart dk-duplex" data-chart="{key}" data-span="{seconds}"{flip}><svg viewBox="0 0 1000 224" preserveAspectRatio="none" role="img" aria-label="{label}"><path class="dk-grid" d="M0 56H1000M0 168H1000"/><path class="dk-axis" d="M0 112H1000"/><g data-keep fill="none" shape-rendering="crispEdges"></g></svg><i class="dk-probe" hidden></i><output class="dk-tip" hidden></output></div>"#
    )
}

/// Download above the middle line and upload below it, each side with its own
/// scale so that a small upload is still a shape.
pub fn mirror(points: &[Point], seconds: f64, label: &str) -> String {
    const W: f64 = 1000.;
    const H: f64 = 260.;
    const MID: f64 = 150.;
    let peak = points
        .iter()
        .fold((0f64, 0f64), |(d, u), p| (d.max(p.down), u.max(p.up)));
    let top = (ceiling(peak.0), ceiling(peak.1));
    let end = points.last().map_or(0., |p| p.at);
    let x = |p: &Point| W - (end - p.at) / seconds * W;
    let down: Vec<_> = points
        .iter()
        .map(|p| (x(p), MID - p.down / top.0 * (MID - 14.)))
        .collect();
    let up: Vec<_> = points
        .iter()
        .map(|p| (x(p), MID + p.up / top.1 * (H - MID - 8.)))
        .collect();
    let mut out = format!(
        r#"<div class="dk-chart" data-chart="{label}" data-span="{seconds}"><svg viewBox="0 0 {W} {H}" preserveAspectRatio="none" role="img" aria-label="{label}">"#
    );
    for y in [14., 82., 205.] {
        let _ = write!(out, r#"<path class="dk-grid" d="M0 {y}H{W}"/>"#);
    }
    let _ = write!(
        out,
        r#"<path class="dk-axis" d="M0 {MID}H{W}"/><path d="{}" fill="url(#dk-down)"/><path class="dk-line down" d="{}"/><path d="{}" fill="url(#dk-up)"/><path class="dk-line up" d="{}"/></svg>"#,
        area(&down, MID),
        curve(&down),
        area(&up, MID),
        curve(&up)
    );
    let _ = write!(
        out,
        r#"<span class="dk-tick" style="top:5.4%">{}</span><span class="dk-tick" style="top:31.5%">{}</span><span class="dk-tick" style="top:78.8%">{}</span><i class="dk-probe" hidden></i><output class="dk-tip" hidden></output></div>"#,
        short(top.0),
        short(top.0 / 2.),
        short(top.1 / 2.)
    );
    out
}

/// The temperature graph leaves pauses in the sample stream unpainted.
pub fn temperature(points: &[Point], seconds: f64, low: f64, high: f64) -> String {
    let end = points.last().map_or(0., |p| p.at);
    let mut out = String::from(
        r#"<svg class="dk-spark" viewBox="0 0 600 120" preserveAspectRatio="none" aria-hidden="true"><path class="dk-grid" d="M0 1H600M0 60H600M0 119H600"/>"#,
    );
    for segment in points.chunk_by(|a, b| b.at - a.at < super::state::GAP) {
        let path: Vec<_> = segment
            .iter()
            .map(|p| {
                (
                    600. * (1. - (end - p.at) / seconds),
                    119. - ((p.down - low) / (high - low)).clamp(0., 1.) * 118.,
                )
            })
            .collect();
        if path.len() > 1 {
            let _ = write!(
                out,
                r#"<path d="{}" fill="url(#dk-one)"/><path class="dk-line" d="{}"/>"#,
                area(&path, 120.),
                curve(&path)
            );
        }
        if let Some((x, y)) = path.last() {
            let _ = write!(
                out,
                r#"<path d="M{x:.1} {y:.1}h0" vector-effect="non-scaling-stroke" stroke="currentColor" stroke-linecap="round" stroke-width="7"/>"#
            );
        }
    }
    out.push_str("</svg>");
    out
}

/// Upload over download as small bars, newest on the right.
pub fn bars(series: Option<&Series>) -> String {
    const N: usize = 30;
    let points: Vec<_> = series
        .map(|s| s.points().rev().take(N).copied().collect())
        .unwrap_or_default();
    let (down, up) = points.iter().fold((20_000f64, 20_000f64), |(d, u), p| {
        (d.max(p.down), u.max(p.up))
    });
    let mut paths = (String::new(), String::new());
    for n in 0..N {
        let x = 118 - n * 4;
        let point = points.get(n).copied().unwrap_or_default();
        // A square root keeps small but real traffic visible.
        let tall = |value: f64, top: f64, room: f64| 1. + (value / top).sqrt() * room;
        let _ = write!(paths.0, "M{x} 11V{:.1}", 11. - tall(point.up, up, 8.));
        let _ = write!(paths.1, "M{x} 13V{:.1}", 13. + tall(point.down, down, 14.));
    }
    format!(
        r#"<svg class="dk-bars" viewBox="0 0 120 28" aria-hidden="true"><path class="up" d="{}"/><path class="down" d="{}"/></svg>"#,
        paths.0, paths.1
    )
}

pub fn meter(percent: f64, class: &str) -> String {
    format!(
        r#"<span class="dk-meter {class}"><i style="width:{:.1}%"></i></span>"#,
        percent.clamp(0., 100.)
    )
}

/// The ruler changes colour at -72 and -65 dBm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    Good,
    Fair,
    Weak,
}

impl Quality {
    pub fn of(signal: i64) -> Self {
        match signal {
            -65.. => Self::Good,
            -72..-65 => Self::Fair,
            _ => Self::Weak,
        }
    }
    pub fn class(self) -> &'static str {
        match self {
            Self::Good => "good",
            Self::Fair => "fair",
            Self::Weak => "weak",
        }
    }
}

pub fn signal(value: i64) -> String {
    let lit = match value {
        -55.. => 4,
        -65..-55 => 3,
        -72..-65 => 2,
        _ => 1,
    };
    let mut out = format!(
        r#"<svg class="dk-signal {}" viewBox="0 0 14 12" aria-hidden="true">"#,
        Quality::of(value).class()
    );
    for n in 0..4 {
        let tall = 3 + n * 3;
        let _ = write!(
            out,
            r#"<rect x="{}" y="{}" width="2.4" height="{tall}" rx=".8"{}/>"#,
            n * 4,
            12 - tall,
            if n < lit { "" } else { r#" opacity=".22""# }
        );
    }
    out.push_str("</svg>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_carry_at_the_point_where_rounding_would() {
        assert_eq!(rate(0.), ("0".into(), "bps"));
        assert_eq!(rate(999_600.), ("1.00".into(), "Mbps"));
        assert_eq!(rate(13_240_000.), ("13.2".into(), "Mbps"));
        assert_eq!(rate(1.2e12), ("1200".into(), "Gbps"));
        assert_eq!(short(155_000.), "155K");
        assert_eq!(bytes(1536.), "1.50 KB");
        assert_eq!(count(15360.), "15,360");
        assert_eq!(count(518.), "518");
        assert_eq!(tally(12.), "12");
        assert_eq!(tally(1_005_600.), "1.01M");
    }

    #[test]
    fn the_axis_is_round_and_never_below_the_peak() {
        for peak in [0., 99_999., 100_001., 34e6, 999e6] {
            assert!(ceiling(peak) >= peak);
        }
        assert_eq!(ceiling(34e6), 50e6);
    }

    #[test]
    fn charts_without_samples_are_still_valid_markup() {
        for chart in [
            mirror(&[], 120., "x"),
            temperature(&[], 60., 0., 1.),
            bars(None),
        ] {
            assert!(!chart.contains("NaN") && !chart.contains("inf"));
        }
    }

    #[test]
    fn the_smooth_line_stays_between_neighbouring_samples() {
        assert_eq!(
            curve(&[(0., 10.), (10., 0.)]),
            "M0.0 10.0C5.0 10.0 5.0 0.0 10.0 0.0"
        );
    }

    #[test]
    fn throughput_keeps_a_common_scale_and_flips_lan_direction() {
        let points = [Point {
            at: 20.,
            down: 40000.,
            up: 10000.,
        }];
        let plot = RatePlot::new(points.iter(), 20., 60., 1000);
        let wan = plot.paths(false);
        assert!(wan.contains("110v-53.0") && wan.contains("114v106.0"));
        assert!(wan.contains(r#"stroke-width="16""#));
        let full = RatePlot::new(points.iter(), 20., 840., 1000);
        assert!(full.paths(false).contains(r#"stroke-width="2""#));
        let lan = plot.paths(true);
        assert!(lan.contains("110v-106.0") && lan.contains("114v53.0"));
        let idle = RatePlot::new([Point::default()].iter(), 0., 60., 320).paths(false);
        assert!(!idle.contains("v-") && !idle.contains("114v"));
    }

    #[test]
    fn narrow_plots_preserve_independent_peaks_and_gaps_in_the_readout() {
        let points = [
            Point {
                at: 0.,
                up: 5.,
                down: 30.,
            },
            Point {
                at: 3.,
                up: 20.,
                down: 1.,
            },
            Point {
                at: 60.,
                up: 0.,
                down: 0.,
            },
        ];
        let plot = RatePlot::new(points.iter(), 60., 60., 12);
        let first = plot.reading(0.).unwrap();
        assert_eq!((first.first, first.point.at), (0., 3.));
        assert_eq!((first.point.up, first.point.down), (20., 30.));
        assert_eq!(plot.reading(first.x), Some(first));
        assert_eq!(plot.reading(0.5), None);
        assert_eq!(plot.reading(1.).unwrap().point, points[2]);
        assert!(RatePlot::default().reading(0.5).is_none());
        let wide = RatePlot::new(points.iter(), 60., 60., 1000);
        assert_eq!(wide.reading(0.).unwrap().point, points[0]);
        assert_eq!(wide.paths(false).matches('M').count(), 4);
    }

    #[test]
    fn signal_grades() {
        for (value, grade) in [
            (-40, "good"),
            (-65, "good"),
            (-66, "fair"),
            (-72, "fair"),
            (-73, "weak"),
        ] {
            assert_eq!(Quality::of(value).class(), grade);
        }
    }
}
