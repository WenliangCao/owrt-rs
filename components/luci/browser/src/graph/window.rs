//! luci-bwc returns overlapping histories, not deltas. The first point is
//! the baseline, included in the divisor but not plotted as a measurement.

use std::collections::VecDeque;
use std::fmt::Write as _;

pub(super) const STEP: usize = 5;
// The original 300px plot excludes two border pixels. Keep that logical
// scale for historical line points and fit it into the responsive SVG.
pub(super) const HEIGHT: usize = 298;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Conntrack,
    Load,
    Interface,
    Wireless,
}

pub(super) struct History {
    width: usize,
    since: f64,
    fill: usize,
    observations: usize,
    rows: VecDeque<[f64; 3]>,
}

impl History {
    pub(super) fn new(width: usize) -> Self {
        let count = (width / STEP).max(1);
        Self {
            width,
            since: 0.0,
            fill: 1,
            observations: 0,
            rows: VecDeque::from(vec![[0.0; 3]; count]),
        }
    }

    pub(super) fn started(&self) -> bool {
        self.since != 0.0
    }

    pub(super) fn ingest(&mut self, mode: Mode, batch: impl IntoIterator<Item = [f64; 4]>) {
        let watermark = self.since;
        let mut previous = None;
        for sample in batch {
            let [time, x, y, z] = sample;
            let prior = previous.replace(sample);
            if time <= watermark || !time.is_finite() || (watermark == 0.0 && prior.is_none()) {
                continue;
            }
            self.since = time;
            self.fill = (self.fill + 1).min(self.rows.len());
            let values = match mode {
                Mode::Load | Mode::Conntrack => [x, y, z],
                // The counters use their *adjacent source* row, even if
                // that row is below the watermark. A gap in the response
                // has no predecessor; don't invent one across requests.
                Mode::Interface => {
                    let Some([before, rx, _, tx]) = prior else {
                        continue;
                    };
                    let elapsed = time - before;
                    if elapsed == 0.0 {
                        continue;
                    }
                    [(x - rx) / elapsed, (z - tx) / elapsed, 0.0]
                }
                // luci-bwc encodes signal/noise as unsigned octets. Both
                // charts derive from the same sample, never two RPCs.
                Mode::Wireless => [y - 155.0, z - 155.0, x * 0.001],
            };
            self.rows.pop_front();
            self.rows
                .push_back(values.map(|n| if n.is_finite() { n.max(0.0) } else { 0.0 }));
            self.observations = self.observations.saturating_add(1);
        }
    }

    pub(super) fn values(&self, channel: usize) -> [f64; 3] {
        let current = self.rows.back().map_or(0.0, |r| r[channel]);
        let (sum, max) = self.rows.iter().fold((0.0, 0.0_f64), |(total, peak), r| {
            (total + r[channel], peak.max(r[channel]))
        });
        [current, sum / self.fill as f64, max]
    }

    // The average divisor includes the baseline and unpaired input rows.
    // A selectable point must have an actual measurement, including zero.
    pub(super) fn len(&self) -> usize {
        self.observations.min(self.rows.len())
    }

    // Range values identify observations, not the slots which move on
    // each tick. The browser clamps a retired selection to the oldest row.
    pub(super) fn first(&self) -> usize {
        self.observations - self.len()
    }

    pub(super) fn sample(&self, index: usize) -> Option<([f64; 3], f64)> {
        let age = self.len().checked_sub(1)?.checked_sub(index)?;
        let row = self.rows[self.rows.len() - 1 - age];
        // Inset the last stroke so both edges are visible.
        let x = self.width.saturating_sub(age * STEP + STEP / 2);
        Some((row, x as f64 / self.width.max(1) as f64))
    }

    pub(super) fn hit(&self, fraction: f64) -> Option<usize> {
        if !(0.0..=1.0).contains(&fraction) {
            return None;
        }
        let age = ((1.0 - fraction) * self.width as f64 / STEP as f64) as usize;
        self.len().checked_sub(1)?.checked_sub(age)
    }

    pub(super) fn bars(&self, channel: usize, ceiling: f64) -> String {
        let mut path = String::new();
        if ceiling <= 0.0 {
            return path;
        }
        // Leave a 4-unit centre gutter between inbound and outbound.
        let half = HEIGHT / 2;
        let (origin, direction) = if channel == 0 {
            (half + 2, 1.)
        } else {
            (half - 2, -1.)
        };
        let scale = (half - 2) as f64 * direction / ceiling;
        for (age, row) in self.rows.iter().rev().take(self.len()).enumerate() {
            if row[channel] > 0.0 {
                let x = self.width.saturating_sub(age * STEP + STEP / 2);
                let _ = write!(path, "M{x} {origin}v{:.2}", row[channel] * scale);
            }
        }
        path
    }

    pub(super) fn points(&self, channel: usize, ceiling: f64) -> String {
        if self.len() == 0 {
            return String::new();
        }
        let scale = if ceiling > 0.0 {
            HEIGHT as f64 / ceiling
        } else {
            0.0
        };
        // Empty ring slots count neither as zero traffic nor as -100 dBm.
        let start = self.rows.len() - self.len();
        let mut points = format!("{},{HEIGHT}", start * STEP);
        let mut y = HEIGHT;
        for (i, row) in self.rows.iter().enumerate().skip(start) {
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
        window.ingest(Mode::Load, rows);
        assert_eq!(window.values(0), [4.0, 4.0, 8.0]);
        let first = window.points(0, 10.0);
        assert_eq!(first, "5,298 5,60 10,179 17,179 17,298");
        window.ingest(Mode::Load, rows);
        assert_eq!(window.points(0, 10.0), first);
        window.ingest(
            Mode::Load,
            [
                [3.0, 999.0, 0.0, 0.0],
                [4.0, 0.0, 0.0, 0.0],
                [5.0, 2.0, 0.0, 0.0],
            ],
        );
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
        let mut zero = History::new(5);
        assert!(zero.points(0, 0.0).is_empty());
        zero.ingest(Mode::Load, [[1., 0., 0., 0.], [2., 0., 0., 0.]]);
        assert_eq!(zero.points(0, 0.0), "0,298 0,298 5,298 5,298");
    }

    #[test]
    fn stable_cursor_across_rollover() {
        let mut h = History::new(10);
        h.ingest(
            Mode::Interface,
            [[1., 0., 0., 0.], [2., 90., 0., 0.], [3., 97., 0., 0.]],
        );
        let cursor = h.first() + 1;
        assert_eq!(h.sample(cursor).unwrap().0[0], 7.);
        h.ingest(Mode::Interface, [[3., 97., 0., 0.], [4., 147., 0., 0.]]);
        assert_eq!(h.sample(cursor - h.first()).unwrap().0[0], 7.);
        h.ingest(Mode::Interface, [[4., 147., 0., 0.], [5., 167., 0., 0.]]);
        assert!(h.first() > cursor);
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn bandwidth_probe_and_bars_skip_the_baseline_and_unpaired_rows() {
        let mut history = History::new(25);
        history.ingest(Mode::Interface, [[10., 1., 0., 2.], [11., 1., 0., 2.]]);
        assert_eq!(history.sample(0), Some(([0.; 3], 0.92)));
        assert_eq!(history.hit(1.), Some(0));
        assert_eq!(history.hit(0.5), None);
        assert!(history.bars(0, 0.).is_empty());
        history.ingest(Mode::Interface, [[12., 7., 0., 4.]]);
        assert_eq!(history.len(), 1);
        history.ingest(Mode::Interface, [[12., 7., 0., 4.], [13., 27., 0., 14.]]);
        assert_eq!(history.sample(1), Some(([20., 10., 0.], 0.92)));
        assert_eq!(history.sample(2), None);
        assert_eq!(history.hit(0.72), Some(0));
        assert_eq!(history.hit(f64::NAN), None);
        assert_eq!(history.bars(0, 20.), "M23 151v147.00");
        assert_eq!(history.bars(1, 20.), "M23 147v-73.50");
    }

    #[test]
    fn counter_overlap_duplicate_time_and_reset() {
        let mut window = History::new(1000);
        window.ingest(
            Mode::Interface,
            [
                [1., 100., 12., 0.],
                [3., 160., 50., 1024.],
                [4., 0., 0., 0.],
            ],
        );
        assert_eq!(window.values(0), [0., 10., 30.]);
        window.ingest(
            Mode::Interface,
            [
                [4., 0., 0., 0.],
                [5., 10., 0., 10.],
                [5., 15., 0., 15.],
                [7., 19., 0., 25.],
            ],
        );
        assert_eq!(window.values(0), [2., 7., 30.]);
        assert_eq!(window.values(1), [5., 527. / 6., 512.]);
        window.ingest(Mode::Interface, [[11., 999., 0., 999.]]);
        assert_eq!(window.values(0), [2., 6., 30.]);
    }

    #[test]
    fn one_radio_sample_feeds_two_scales() {
        let mut window = History::new(100);
        assert!(!window.started());
        window.ingest(
            Mode::Wireless,
            [
                [1., 1., 155., 155.],
                [2., 672000., 210., 162.],
                [3., 101000., 213., 163.],
            ],
        );
        assert!(window.started());
        assert_eq!(window.values(0), [58., 113. / 3., 58.]);
        assert_eq!(window.values(1), [8., 5., 8.]);
        assert_eq!(window.values(2), [101., 773. / 3., 672.]);
    }
}
