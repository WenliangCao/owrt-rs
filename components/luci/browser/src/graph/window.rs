//! luci-bwc returns overlapping histories, not deltas. The first point is
//! the baseline, included in the divisor but not plotted as a measurement.

use std::collections::VecDeque;
use std::fmt::Write as _;

pub(super) const STEP: usize = 5;
const HEIGHT: usize = 298;

pub(super) struct History {
    width: usize,
    since: f64,
    fill: usize,
    rows: VecDeque<[f64; 3]>,
}

impl History {
    pub(super) fn new(width: usize) -> Self {
        let count = (width / STEP).max(1);
        Self {
            width,
            since: 0.0,
            fill: 1,
            rows: VecDeque::from(vec![[0.0; 3]; count]),
        }
    }

    pub(super) fn ingest(&mut self, batch: impl IntoIterator<Item = [f64; 4]>) {
        let watermark = self.since;
        for [time, x, y, z] in batch.into_iter().skip(usize::from(watermark == 0.0)) {
            if time <= watermark || !time.is_finite() {
                continue;
            }
            self.since = time;
            self.fill = (self.fill + 1).min(self.rows.len());
            self.rows.pop_front();
            self.rows
                .push_back([x, y, z].map(|n| if n.is_finite() { n.max(0.0) } else { 0.0 }));
        }
    }

    pub(super) fn values(&self, channel: usize) -> [f64; 3] {
        let current = self.rows.back().map_or(0.0, |r| r[channel]);
        let (sum, max) = self.rows.iter().fold((0.0, 0.0_f64), |(total, peak), r| {
            (total + r[channel], peak.max(r[channel]))
        });
        [current, sum / self.fill as f64, max]
    }

    pub(super) fn points(&self, channel: usize, ceiling: f64) -> String {
        let scale = if ceiling > 0.0 {
            HEIGHT as f64 / ceiling
        } else {
            0.0
        };
        let mut points = format!("0,{HEIGHT}");
        let mut y = HEIGHT;
        for (i, row) in self.rows.iter().enumerate() {
            y = HEIGHT.saturating_sub((row[channel] * scale).floor() as usize);
            let _ = write!(points, " {},{y}", i * STEP);
        }
        let _ = write!(points, " {0},{y} {0},{HEIGHT}", self.width);
        points
    }
}

// Scale in binary groups, then round *up to the next* grid mark even when
// the peak is exactly divisible. A zero window is flat, not an invalid SVG.
pub(super) fn axis(peak: f64) -> f64 {
    if peak <= 0.0 {
        return 0.0;
    }
    let bits = peak.log2().floor() as i32;
    let unit = 2f64.powi(bits - bits % 10);
    let n = peak / unit;
    let step = unit
        * if n < 5.0 {
            2.0
        } else if n < 50.0 {
            10.0
        } else if n < 500.0 {
            100.0
        } else {
            1000.0
        };
    peak + step - peak % step
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_replay_and_rollover() {
        let mut window = History::new(17);
        let rows = [
            [1.0, 99.0, 4.0, 5.0],
            [2.0, 8.0, 5.0, 3.0],
            [3.0, 4.0, 0.0, 2.0],
        ];
        window.ingest(rows);
        assert_eq!(window.values(0), [4.0, 4.0, 8.0]);
        let first = window.points(0, 10.0);
        assert_eq!(first, "0,298 0,298 5,60 10,179 17,179 17,298");
        window.ingest(rows);
        assert_eq!(window.points(0, 10.0), first);
        window.ingest([
            [3.0, 999.0, 0.0, 0.0],
            [4.0, 0.0, 0.0, 0.0],
            [5.0, 2.0, 0.0, 0.0],
        ]);
        assert_eq!(window.values(0), [2.0, 2.0, 4.0]);
        assert_eq!(window.values(1), [0.0; 3]);
    }

    #[test]
    fn exact_marks_and_zero() {
        for (peak, next) in [
            (0.0, 0.0),
            (4.0, 6.0),
            (5.0, 10.0),
            (50.0, 100.0),
            (500.0, 1000.0),
            (1000.0, 2000.0),
            (1024.0, 2048.0),
        ] {
            assert_eq!(axis(peak), next);
        }
        assert_eq!(History::new(5).points(0, 0.0), "0,298 0,298 5,298 5,298");
    }
}
