//! Geometry, the rows that remain visible across refreshes, and the
//! first-observation labels on the graph. No DOM or radio access here.
use crate::key::key;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Band {
    Low,
    Mid,
    High,
}
impl Band {
    pub const ALL: [Self; 3] = [Self::Low, Self::Mid, Self::High];
    pub const fn number(self) -> u8 {
        match self {
            Self::Low => 2,
            Self::Mid => 5,
            Self::High => 6,
        }
    }
    pub const fn name(self) -> &'static str {
        match self {
            Self::Low => "2.4GHz",
            Self::Mid => "5GHz",
            Self::High => "6GHz",
        }
    }
}

// The old UI emulates this 64-bit LCG using arrays of 16-bit limbs. The
// seed truncates to 32 bits *after* subtraction; the state does not.
pub(super) fn color(id: &str) -> String {
    let mut state = u64::from(key(id).wrapping_sub(1));
    let mut draw = || {
        state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
        ((state >> 33) % 0x7fff_ffff) as f64 / 0x7fff_ffffi32 as f64
    };
    let r = (draw() * 128.) as i32 + 1;
    let g = (draw() * 128.) as i32 + 1;
    let low = (128 - r - g).max(0);
    let high = if r + g < 128 { 128 } else { 255 - r - g };
    let b = low + (draw() * f64::from(high - low)).floor() as i32;
    format!("#{:02x}{:02x}{:02x}", 255 - r, 255 - g, 255 - b)
}

#[derive(Clone, Debug)]
pub(super) struct Shape {
    pub center: i32,
    pub radius: f64,
    pub width: String,
}

impl Shape {
    pub fn mhz(center: i32, width: i32) -> Self {
        Self {
            center,
            radius: f64::from(width) / 10.,
            width: format!("{width} MHz"),
        }
    }
    pub fn secondary(&mut self, first: i32, second: i32) {
        // The original view owns one outline per BSSID. When multiple
        // centers are supplied the final segment replaces the first.
        match first.abs_diff(second) {
            8 => *self = Self::mhz(second, 160),
            9.. => *self = Self::split(second),
            _ => {}
        }
    }
    pub fn split(center: i32) -> Self {
        Self {
            width: "80+80 MHz".into(),
            ..Self::mhz(center, 80)
        }
    }
}

#[derive(Debug)]
pub(super) struct Network {
    pub id: String,
    pub name: Option<String>,
    pub channel: i32,
    pub mode: String,
    pub signal: i32,
    pub quality: u16,
    pub shape: Shape,
}

pub(super) struct Plot {
    pub data: Network,
    pub label: String,
    pub color: String,
    pub stale: bool,
    // The original outline changes every observation, but its primary
    // overlay is updated only on a wide-channel observation.
    pub primary: Option<(i32, i32)>,
}

impl Plot {
    pub fn new(data: Network) -> Self {
        let label = data
            .name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&data.id)
            .to_owned();
        Self {
            label,
            color: color(&data.id),
            primary: (data.shape.radius > 2.).then_some((data.channel, data.signal)),
            data,
            stale: false,
        }
    }
    fn update(&mut self, data: Network) {
        if data.shape.radius > 2. {
            self.primary = Some((data.channel, data.signal))
        }
        self.data = data;
    }
    fn retained(&self) -> usize {
        let n = &self.data;
        size_of::<Self>()
            + self.color.len()
            + self.label.len()
            + n.id.len()
            + n.name.as_ref().map_or(0, String::len)
            + n.mode.len()
            + n.shape.width.len()
    }
}

/// First sight controls paint order and the label. Current observations
/// precede missing rows, whose opacity changes but whose order is stable.
#[derive(Default)]
pub(super) struct History {
    pub plots: Vec<Plot>,
    pub rows: Vec<usize>,
}

impl History {
    pub fn update(&mut self, current: Vec<Network>) {
        // One gateway batch's allowance for stale entries. Never evict a
        // current observation, or grow without bound across a long session.
        self.replace(current, 4 << 20);
    }
    fn replace(&mut self, current: Vec<Network>, mut budget: usize) {
        let mut ids: Vec<_> = current.iter().map(|item| item.id.as_str()).collect();
        ids.sort_unstable();
        self.plots.retain_mut(|plot| {
            plot.stale = ids.binary_search(&plot.data.id.as_str()).is_err();
            if !plot.stale {
                return true;
            }
            match budget.checked_sub(plot.retained()) {
                Some(left) => {
                    budget = left;
                    true
                }
                None => false,
            }
        });
        let mut index: HashMap<_, _> = self
            .plots
            .iter()
            .enumerate()
            .map(|(i, p)| (p.data.id.clone(), i))
            .collect();
        self.rows.clear();
        for network in current {
            let i = if let Some(&i) = index.get(&network.id) {
                self.plots[i].update(network);
                i
            } else {
                let i = self.plots.len();
                index.insert(network.id.clone(), i);
                self.plots.push(Plot::new(network));
                i
            };
            self.rows.push(i);
        }
        self.rows.extend(
            self.plots
                .iter()
                .enumerate()
                .filter_map(|(i, p)| p.stale.then_some(i)),
        );
        // The comparator in the reference is not a total order: different
        // channels compare positive both ways. Preserve the input order
        // between runs and only sort within contiguous equal-channel runs.
        let get = |i: usize| &self.plots[i].data;
        for group in self
            .rows
            .chunk_by_mut(|a, b| get(*a).channel == get(*b).channel)
        {
            group.sort_by(|a, b| {
                let (a, b) = (get(*a), get(*b));
                a.name
                    .as_deref()
                    .unwrap_or_default()
                    .encode_utf16()
                    .cmp(b.name.as_deref().unwrap_or_default().encode_utf16())
                    .then(a.id.cmp(&b.id))
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn network(mac: &str, name: &str, channel: i32) -> Network {
        Network {
            id: mac.into(),
            name: Some(name.into()),
            channel,
            mode: "Master".into(),
            signal: -43,
            quality: 56,
            shape: Shape::mhz(channel, 20),
        }
    }
    #[test]
    fn original_color_sequence_for_synthetic_bssids() {
        for (tail, expected) in [("01", "#db82cc"), ("02", "#ef7fc8"), ("65", "#beadb8")] {
            assert_eq!(color(&format!("02:00:00:00:01:{tail}")), expected)
        }
    }
    #[test]
    fn history_separates_first_labels_from_live_rows_and_bounds_only_missing_data() {
        let mut h = History::default();
        h.update(vec![
            network("a", "Old", 11),
            network("b", "B", 1),
            network("c", "A", 1),
        ]);
        assert_eq!(h.rows, [0, 2, 1]);
        h.update(vec![network("a", "New", 11)]);
        assert_eq!(h.plots[0].label, "Old");
        assert_eq!(h.plots[0].data.name.as_deref(), Some("New"));
        assert!(h.plots[1].stale && h.plots[2].stale);
        h.replace(vec![network("c", "C", 1)], 0);
        assert_eq!(h.rows, [0]);
        assert_eq!(h.plots[0].data.id, "c");
        assert!(!h.plots[0].stale);
    }
    #[test]
    fn narrowing_keeps_only_the_previous_primary_overlay() {
        let mut item = network("x", "old", 6);
        item.shape = Shape::mhz(8, 40);
        item.signal = -30;
        let mut old = Plot::new(item);
        old.update(network("x", "new", 11));
        assert_eq!(old.primary, Some((6, -30)));
        assert_eq!(old.data.channel, 11);
    }
    #[test]
    fn adjacent_and_disjoint_wide_segments_use_the_final_outline() {
        let mut shape = Shape::mhz(42, 80);
        shape.secondary(42, 50);
        assert_eq!((shape.center, shape.width.as_str()), (50, "160 MHz"));
        shape.secondary(42, 106);
        assert_eq!((shape.center, shape.width.as_str()), (106, "80+80 MHz"));
    }
}
