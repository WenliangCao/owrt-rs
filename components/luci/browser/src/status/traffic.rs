//! Bounded browser-side history for byte counters already included in the
//! overview response. No additional requests are made for this chart.

use js_sys::Date;
use std::{cell::RefCell, collections::BTreeMap, fmt::Write as _, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::Element;

const MAX_SAMPLES: usize = 120;
const MAX_GAP_MS: u64 = 15_000;
const MIN_GAP_MS: u64 = 500;
const WIDTH: f64 = 1000.0;
const BASELINE: f64 = 90.0;
const AMPLITUDE: f64 = 70.0;
const BAR: f64 = WIDTH / MAX_SAMPLES as f64 * 0.72;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sample {
    at: u64,
    rx: f64,
    tx: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Observation {
    at: u64,
    scope: String,
    counters: BTreeMap<String, (u64, u64)>,
}

#[derive(Default)]
struct State {
    samples: Vec<Sample>,
    last: Option<Observation>,
    source_count: usize,
}

#[derive(Clone)]
pub(super) struct Traffic {
    state: Rc<RefCell<State>>,
}

fn find_root(view: &Element) -> Result<Option<Element>, JsValue> {
    view.query_selector("[data-traffic]")
}

fn sources(root: &Element) -> Result<BTreeMap<String, (u64, u64)>, JsValue> {
    let nodes = root.query_selector_all("[data-traffic-device]")?;
    let mut result = BTreeMap::new();
    for index in 0..nodes.length() {
        let Some(node) = nodes.item(index) else {
            continue;
        };
        let node: Element = node.dyn_into()?;
        let Some(name) = node.get_attribute("data-traffic-device") else {
            continue;
        };
        let Some(rx) = node
            .get_attribute("data-rx")
            .and_then(|value| value.parse::<u64>().ok())
        else {
            continue;
        };
        let Some(tx) = node
            .get_attribute("data-tx")
            .and_then(|value| value.parse::<u64>().ok())
        else {
            continue;
        };
        result.insert(name, (rx, tx));
    }
    Ok(result)
}

fn escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn rate(bytes_per_second: f64) -> String {
    if !bytes_per_second.is_finite() || bytes_per_second < 0. {
        return "—".into();
    }
    let bits = bytes_per_second * 8.;
    if bits < 1000. {
        return format!("{bits:.0} b/s");
    }
    let mut value = bits / 1000.;
    let mut unit = "kb/s";
    for next in ["Mb/s", "Gb/s"] {
        if value < 1000. {
            break;
        }
        value /= 1000.;
        unit = next;
    }
    if value >= 100. {
        format!("{value:.0} {unit}")
    } else if value >= 10. {
        format!("{value:.1} {unit}")
    } else {
        format!("{value:.2} {unit}")
    }
}

fn clock(at: u64) -> String {
    let date = Date::new(&(at as f64).into());
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        date.get_full_year(),
        date.get_month() + 1,
        date.get_date(),
        date.get_hours(),
        date.get_minutes(),
        date.get_seconds()
    )
}

fn set_text(root: &Element, selector: &str, value: &str) -> Result<(), JsValue> {
    if let Some(node) = root.query_selector(selector)? {
        node.set_text_content(Some(value));
    }
    Ok(())
}

fn sample_x(samples: &[Sample], at: u64) -> f64 {
    let Some(first) = samples.first() else {
        return WIDTH;
    };
    let Some(last) = samples.last() else {
        return WIDTH;
    };
    if last.at <= first.at {
        return WIDTH;
    }
    (at.saturating_sub(first.at) as f64 / (last.at - first.at) as f64 * WIDTH).clamp(0., WIDTH)
}

fn axis_indices(samples: &[Sample]) -> [usize; 5] {
    let first = samples[0].at as i128;
    let span = (samples[samples.len() - 1].at as i128 - first).max(0);
    let mut result = [0; 5];
    for (slot, percent) in [0_i128, 25, 50, 75, 100].iter().enumerate() {
        let target = first + span * *percent / 100;
        let mut best = 0;
        let mut distance = i128::MAX;
        for (index, sample) in samples.iter().enumerate() {
            let distance_now = (sample.at as i128 - target).abs();
            if distance_now < distance {
                distance = distance_now;
                best = index;
            }
        }
        result[slot] = best;
    }
    result
}

fn axis_html(samples: &[Sample], short: &[&str], full: &[String]) -> String {
    let mut out = String::new();
    for index in axis_indices(samples) {
        let stamp = short.get(index).copied().unwrap_or("");
        let title = full.get(index).map_or("", String::as_str);
        let _ = write!(
            out,
            r#"<span data-traffic-time="{}" title="{}">{}</span>"#,
            samples[index].at,
            escape(title),
            escape(stamp)
        );
    }
    out
}

fn svg(samples: &[Sample], full: &[String], upload: &str, download: &str) -> String {
    let max = samples
        .iter()
        .flat_map(|sample| [sample.rx, sample.tx])
        .fold(0_f64, f64::max);
    let scale = if max > 0. { max } else { 1. };
    let first = samples.first().copied().unwrap_or(Sample {
        at: 0,
        rx: 0.,
        tx: 0.,
    });
    let last = samples.last().copied().unwrap_or(first);
    let mut out = String::new();
    let _ = write!(
        out,
        r#"<title>{} {} · {} {}</title><path class="hl-grid" d="M0 20H1000 M0 90H1000 M0 160H1000"/><line class="hl-axis" x1="0" y1="90" x2="1000" y2="90"/>"#,
        escape(upload),
        escape(&rate(last.tx)),
        escape(download),
        escape(&rate(last.rx))
    );
    let xs: Vec<f64> = samples
        .iter()
        .map(|sample| sample_x(samples, sample.at))
        .collect();
    let mut up_path = String::new();
    let mut down_path = String::new();
    for (index, sample) in samples.iter().enumerate() {
        let left = (xs[index] - BAR / 2.).clamp(0., WIDTH - BAR);
        let up = (sample.tx / scale * AMPLITUDE).max(0.);
        let down = (sample.rx / scale * AMPLITUDE).max(0.);
        let _ = write!(
            up_path,
            "M{left:.2} {:.2}h{BAR:.2}v{up:.2}h-{BAR:.2}Z",
            BASELINE - up
        );
        let _ = write!(down_path, "M{left:.2} 90.00h{BAR:.2}v{down:.2}h-{BAR:.2}Z");
    }
    let _ = write!(
        out,
        r#"<path class="hl-fill-tx" d="{up_path}"/><path class="hl-fill-rx" d="{down_path}"/>"#
    );
    out.push_str(r#"<g class="hl-samples">"#);
    for (index, sample) in samples.iter().enumerate() {
        let x = xs[index];
        let left = if index == 0 {
            0.
        } else {
            (xs[index - 1] + x) / 2.
        };
        let right = if index + 1 == samples.len() {
            WIDTH
        } else {
            (x + xs[index + 1]) / 2.
        };
        let width = (right - left).max(1.);
        let stamp = full.get(index).map_or("", String::as_str);
        let title = format!(
            "{} · {} {} · {} {}",
            stamp,
            upload,
            rate(sample.tx),
            download,
            rate(sample.rx)
        );
        let _ = write!(
            out,
            r#"<rect class="hl-sample" x="{left:.2}" y="0" width="{width:.2}" height="180" fill="transparent" pointer-events="all"><title>{}</title></rect>"#,
            escape(&title)
        );
    }
    out.push_str("</g>");
    out
}

fn advance(state: &mut State, scope: &str, current: BTreeMap<String, (u64, u64)>, now: u64) {
    state.source_count = current.len();
    if scope == "none" || current.is_empty() {
        state.samples.clear();
        state.last = None;
        state.source_count = 0;
        return;
    }
    let next = Observation {
        at: now,
        scope: scope.to_owned(),
        counters: current,
    };
    let Some(previous) = state.last.take() else {
        state.last = Some(next);
        return;
    };
    // A new scope or source set is a different measurement, not a new point
    // on the old line.
    if previous.scope != next.scope || previous.counters.keys().ne(next.counters.keys()) {
        state.samples.clear();
        state.last = Some(next);
        return;
    }
    let gap = now.saturating_sub(previous.at);
    if gap < MIN_GAP_MS {
        state.last = Some(previous);
        return;
    }
    if gap > MAX_GAP_MS {
        state.samples.clear();
        state.last = Some(next);
        return;
    }
    let mut rx = 0_u64;
    let mut tx = 0_u64;
    let mut reset = false;
    for (name, &(current_rx, current_tx)) in &next.counters {
        let Some(&(old_rx, old_tx)) = previous.counters.get(name) else {
            reset = true;
            break;
        };
        let Some(delta_rx) = current_rx.checked_sub(old_rx) else {
            reset = true;
            break;
        };
        let Some(delta_tx) = current_tx.checked_sub(old_tx) else {
            reset = true;
            break;
        };
        rx = rx.saturating_add(delta_rx);
        tx = tx.saturating_add(delta_tx);
    }
    if reset {
        state.samples.clear();
        state.last = Some(next);
        return;
    }
    let seconds = gap as f64 / 1000.;
    state.samples.push(Sample {
        at: now,
        rx: rx as f64 / seconds,
        tx: tx as f64 / seconds,
    });
    if state.samples.len() > MAX_SAMPLES {
        let drop = state.samples.len() - MAX_SAMPLES;
        state.samples.drain(..drop);
    }
    state.last = Some(next);
}

impl Traffic {
    pub(super) fn activate(view: &Element) -> Result<Self, JsValue> {
        let traffic = Self {
            state: Rc::new(RefCell::new(State::default())),
        };
        traffic.observe(view);
        traffic.draw(view)?;
        Ok(traffic)
    }

    pub(super) fn observe(&self, view: &Element) {
        let Ok(Some(root)) = find_root(view) else {
            return;
        };
        let Ok(current) = sources(&root) else {
            return;
        };
        let scope = root.get_attribute("data-traffic-scope").unwrap_or_default();
        let now = Date::now().max(0.) as u64;
        advance(&mut self.state.borrow_mut(), &scope, current, now);
    }

    pub(super) fn draw(&self, view: &Element) -> Result<(), JsValue> {
        let Some(root) = find_root(view)? else {
            return Ok(());
        };
        let Some(chart) = root.query_selector(".hl-traffic-chart")? else {
            return Ok(());
        };
        let Some(svg_node) = chart.query_selector(".hl-traffic-svg")? else {
            return Ok(());
        };
        let Some(empty) = chart.query_selector("[data-traffic-empty]")? else {
            return Ok(());
        };
        let axis = root.query_selector("[data-traffic-axis]")?;
        let state = self.state.borrow();
        if state.samples.is_empty() {
            svg_node.set_attribute("hidden", "")?;
            empty.remove_attribute("hidden")?;
            if let Some(axis) = &axis {
                axis.set_attribute("hidden", "")?;
                axis.set_inner_html("");
            }
            let label = if state.source_count == 0 {
                "data-label-empty"
            } else {
                "data-label-waiting"
            };
            let message = root.get_attribute(label).unwrap_or_default();
            empty.set_inner_html(&format!(
                r#"<span class="hl-pulse" aria-hidden="true"></span>{}"#,
                escape(&message)
            ));
            set_text(&root, "[data-traffic-tx-now]", "—")?;
            set_text(&root, "[data-traffic-rx-now]", "—")?;
            set_text(&root, "[data-traffic-peak-tx]", "—")?;
            set_text(&root, "[data-traffic-peak-rx]", "—")?;
            set_text(&root, "[data-traffic-span]", "—")?;
            set_text(&root, "[data-traffic-count]", "0")?;
            return Ok(());
        }
        let upload = root.get_attribute("data-label-upload").unwrap_or_default();
        let download = root
            .get_attribute("data-label-download")
            .unwrap_or_default();
        let full: Vec<String> = state
            .samples
            .iter()
            .map(|sample| clock(sample.at))
            .collect();
        let short: Vec<&str> = full
            .iter()
            .map(|stamp| stamp.get(11..).unwrap_or(stamp))
            .collect();
        svg_node.remove_attribute("hidden")?;
        empty.set_attribute("hidden", "")?;
        svg_node.set_inner_html(&svg(&state.samples, &full, &upload, &download));
        if let Some(axis) = axis {
            axis.remove_attribute("hidden")?;
            axis.set_inner_html(&axis_html(&state.samples, &short, &full));
        }
        svg_node.set_attribute(
            "aria-label",
            &format!(
                "{upload} {} · {download} {}",
                rate(state.samples.last().map_or(0., |sample| sample.tx)),
                rate(state.samples.last().map_or(0., |sample| sample.rx))
            ),
        )?;
        let first = state.samples[0].at;
        let last = state.samples[state.samples.len() - 1];
        let span = last.at.saturating_sub(first) / 1000;
        set_text(&root, "[data-traffic-tx-now]", &rate(last.tx))?;
        set_text(&root, "[data-traffic-rx-now]", &rate(last.rx))?;
        let peak_tx = state
            .samples
            .iter()
            .map(|sample| sample.tx)
            .fold(0., f64::max);
        let peak_rx = state
            .samples
            .iter()
            .map(|sample| sample.rx)
            .fold(0., f64::max);
        set_text(&root, "[data-traffic-peak-tx]", &rate(peak_tx))?;
        set_text(&root, "[data-traffic-peak-rx]", &rate(peak_rx))?;
        set_text(&root, "[data-traffic-span]", &span.to_string())?;
        set_text(
            &root,
            "[data-traffic-count]",
            &state.samples.len().to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(devices: &[(&str, u64, u64)]) -> BTreeMap<String, (u64, u64)> {
        devices
            .iter()
            .map(|(name, rx, tx)| ((*name).into(), (*rx, *tx)))
            .collect()
    }

    #[test]
    fn rates_are_decimal_bits_per_second_and_reject_non_finite_values() {
        assert_eq!(rate(125.), "1.00 kb/s");
        assert_eq!(rate(125_000.), "1.00 Mb/s");
        assert_eq!(rate(f64::NAN), "—");
        assert_eq!(rate(-1.), "—");
    }

    #[test]
    fn svg_contains_bounded_real_samples_only() {
        let samples = [
            Sample {
                at: 1_000,
                rx: 200.,
                tx: 100.,
            },
            Sample {
                at: 6_000,
                rx: 400.,
                tx: 300.,
            },
        ];
        let full = [
            "2026-12-27 11:18:01".to_owned(),
            "2026-12-27 11:18:06".to_owned(),
        ];
        let chart = svg(&samples, &full, "Upload", "Download");
        assert_eq!(chart.matches(r##"class="hl-fill-tx""##).count(), 1);
        assert_eq!(chart.matches(r##"class="hl-fill-rx""##).count(), 1);
        assert_eq!(chart.matches(r##"class="hl-sample""##).count(), 2);
        assert!(chart.contains("Download 3.20 kb/s"));
        assert!(chart.contains("2026-12-27 11:18:01 · Upload 800 b/s · Download 1.60 kb/s"));
        assert!(chart.contains("v52.50"));
    }

    #[test]
    fn time_axis_uses_five_equidistant_real_sample_marks() {
        let samples = [
            Sample {
                at: 1_000,
                rx: 1.,
                tx: 1.,
            },
            Sample {
                at: 3_000,
                rx: 1.,
                tx: 1.,
            },
            Sample {
                at: 4_000,
                rx: 1.,
                tx: 1.,
            },
            Sample {
                at: 10_000,
                rx: 1.,
                tx: 1.,
            },
            Sample {
                at: 11_000,
                rx: 1.,
                tx: 1.,
            },
        ];
        let indices = axis_indices(&samples);
        assert_eq!(indices, [0, 1, 2, 3, 4]);
        assert!(indices.iter().all(|index| *index < samples.len()));
        let short = ["11:18:01", "11:18:03", "11:18:04", "11:18:10", "11:18:11"];
        let full = short.map(|stamp| format!("2026-12-27 {stamp}"));
        let html = axis_html(&samples, &short, &full);
        assert_eq!(html.matches("<span data-traffic-time=").count(), 5);
        assert!(html.contains(r#"data-traffic-time="1000""#));
        assert!(html.contains(r#"data-traffic-time="11000""#));
        assert!(html.contains("11:18:04"));
        assert_eq!(sample_x(&samples, 1_000), 0.);
        assert_eq!(sample_x(&samples, 11_000), WIDTH);
    }

    #[test]
    fn real_deltas_produce_rates_and_scope_changes_reset_history() {
        let mut state = State::default();
        advance(&mut state, "wan", observation(&[("wan", 100, 50)]), 1_000);
        assert!(state.samples.is_empty());
        advance(
            &mut state,
            "wan",
            observation(&[("wan", 1_100, 550)]),
            6_000,
        );
        assert_eq!(state.samples.len(), 1);
        assert_eq!(state.samples[0].rx, 200.);
        assert_eq!(state.samples[0].tx, 100.);
        advance(
            &mut state,
            "ports",
            observation(&[("wan", 2_100, 1_050)]),
            11_000,
        );
        assert!(state.samples.is_empty());
        advance(
            &mut state,
            "ports",
            observation(&[("wan", 3_100, 1_550)]),
            16_000,
        );
        assert_eq!(state.samples.len(), 1);
        assert_eq!(state.samples[0].rx, 200.);
    }

    #[test]
    fn source_set_changes_never_join_unrelated_counters() {
        let mut state = State::default();
        advance(&mut state, "ports", observation(&[("wan", 100, 50)]), 1_000);
        advance(
            &mut state,
            "ports",
            observation(&[("wan", 1_100, 550), ("lan1", 1, 1)]),
            6_000,
        );
        assert!(state.samples.is_empty());
        advance(
            &mut state,
            "ports",
            observation(&[("wan", 2_100, 1_050)]),
            11_000,
        );
        assert!(state.samples.is_empty());
    }

    #[test]
    fn counter_wrap_and_long_pause_reset_without_a_zero_sample() {
        for (next, at) in [
            (observation(&[("wan", 50, 50)]), 11_000),
            (observation(&[("wan", 10_100, 5_050)]), 26_000),
        ] {
            let mut state = State::default();
            advance(
                &mut state,
                "wan",
                observation(&[("wan", 1_100, 550)]),
                1_000,
            );
            advance(
                &mut state,
                "wan",
                observation(&[("wan", 2_100, 1_050)]),
                6_000,
            );
            assert_eq!(state.samples.len(), 1);
            advance(&mut state, "wan", next, at);
            assert!(state.samples.is_empty());
        }
    }

    #[test]
    fn short_interval_keeps_the_previous_baseline_and_history_is_bounded() {
        let mut state = State::default();
        advance(&mut state, "wan", observation(&[("wan", 0, 0)]), 1_000);
        advance(&mut state, "wan", observation(&[("wan", 100, 100)]), 1_200);
        assert_eq!(state.last.as_ref().unwrap().at, 1_000);
        advance(&mut state, "wan", observation(&[("wan", 500, 500)]), 6_000);
        assert_eq!(state.samples[0].rx, 100.);
        for step in 2..=140 {
            advance(
                &mut state,
                "wan",
                observation(&[("wan", step * 500, step * 500)]),
                1_000 + step * 5_000,
            );
        }
        assert_eq!(state.samples.len(), MAX_SAMPLES);
        assert_eq!(state.samples[0].at, 106_000);
        assert_eq!(state.samples[MAX_SAMPLES - 1].at, 701_000);
    }
}
