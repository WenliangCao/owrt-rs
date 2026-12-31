//! Bounded browser-side history for byte counters already included in the
//! overview response. No additional requests are made for this chart.

use js_sys::Date;
use std::{cell::RefCell, collections::BTreeMap, fmt::Write as _, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, Event, HtmlElement, HtmlInputElement};

const MAX_SAMPLES: usize = 120;
const MAX_GAP_MS: u64 = 15_000;
const MIN_GAP_MS: u64 = 500;
// Match the 1000 × 180 viewBox. Reserve two units on each side of the
// centre line and three at the outside edge for the largest bar.
const WIDTH: f64 = 1000.0;
const BASELINE: f64 = 90.0;
const AMPLITUDE: f64 = 85.0;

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
        return format!("{bits:.0} bps");
    }
    let mut value = bits / 1000.;
    let mut unit = "kbps";
    for next in ["Mbps", "Gbps"] {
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

// A short history stays at the right edge. One slot is one overview interval.
// Extend the visible span if the network delivered 120 observations more slowly.
fn window(samples: &[Sample]) -> (u64, u64) {
    let end = samples.last().map_or(0, |sample| sample.at);
    let start = end.saturating_sub((MAX_SAMPLES - 1) as u64 * super::OVERVIEW_INTERVAL as u64);
    (
        start.min(samples.first().map_or(end, |sample| sample.at)),
        end,
    )
}

fn sample_x(samples: &[Sample], at: u64) -> f64 {
    let (start, end) = window(samples);
    if start == end {
        return WIDTH;
    }
    at.saturating_sub(start).min(end - start) as f64 / (end - start) as f64 * WIDTH
}

// Axis labels are wall clock ticks. No values, zero bars or hit regions are
// created for the time before the first measurement.
fn axis_html(samples: &[Sample], now: &str, stamp: impl Fn(u64) -> String) -> String {
    let (start, end) = window(samples);
    let mut out = String::new();
    for step in 0..=4 {
        let at = if step == 4 {
            end
        } else {
            start + (end - start) / 4 * step
        };
        let title = stamp(at);
        let short = escape(title.get(11..16).unwrap_or(&title));
        let _ = write!(
            out,
            r#"<span data-traffic-time="{at}" title="{}">"#,
            escape(&title)
        );
        if step == 4 {
            let _ = write!(out, "<span>{}</span><time>{short}</time>", escape(now));
        } else {
            out.push_str(&short);
        }
        out.push_str("</span>");
    }
    out
}

fn svg(samples: &[Sample]) -> String {
    let max = samples
        .iter()
        .flat_map(|sample| [sample.rx, sample.tx])
        .fold(0_f64, f64::max);
    let scale = if max > 0. { max } else { 1. };
    let mut out = String::from(
        r#"<path class="hl-grid" d="M0 45H1000 M0 135H1000"/><path class="hl-axis" d="M0 90H1000"/>"#,
    );
    for (class, direction) in [("tx", -1.), ("rx", 1.)] {
        let _ = write!(out, r#"<path class="hl-fill-{class}" d=""#);
        for sample in samples {
            let rate = if class == "tx" { sample.tx } else { sample.rx };
            if rate > 0. {
                let x = sample_x(samples, sample.at).clamp(2., WIDTH - 2.);
                let height = direction * rate / scale * AMPLITUDE;
                let y = BASELINE + 2. * direction;
                let _ = write!(out, "M{x:.2} {y:.0}v{height:.2}");
            }
        }
        out.push_str(r#""/>"#);
    }
    out
}

fn hit(samples: &[Sample], fraction: f64) -> Option<usize> {
    let (start, end) = window(samples);
    if !(0.0..=1.0).contains(&fraction) {
        return None;
    }
    let target = start + ((end - start) as f64 * fraction) as u64;
    let next = samples.partition_point(|sample| sample.at < target);
    [next.checked_sub(1), Some(next)]
        .into_iter()
        .flatten()
        .filter_map(|i| Some((samples.get(i)?.at.abs_diff(target), i)))
        .min()
        .filter(|(distance, _)| *distance <= super::OVERVIEW_INTERVAL as u64 / 2)
        .map(|(_, i)| i)
}

fn probe(chart: &Element, samples: &[Sample], index: Option<usize>) -> Result<(), JsValue> {
    let Some(bubble) = chart.query_selector(".hl-chart-probe")? else {
        return Ok(());
    };
    let Some(sample) = index.and_then(|i| samples.get(i)) else {
        bubble.set_attribute("hidden", "")?;
        return Ok(());
    };
    let stamp = sample.at.to_string();
    if bubble.get_attribute("data-at").as_deref() != Some(&stamp) {
        let x = sample_x(samples, sample.at) * 100. / WIDTH;
        if let Some(el) = chart.dyn_ref::<HtmlElement>() {
            el.style().set_property("--sample-x", &format!("{x:.2}%"))?;
        }
        bubble.set_attribute("data-side", if x > 50. { "left" } else { "right" })?;
        set_text(&bubble, ".tx", &format!("↑ {}", rate(sample.tx)))?;
        set_text(&bubble, ".rx", &format!("↓ {}", rate(sample.rx)))?;
        bubble.set_attribute("data-at", &stamp)?;
    }
    bubble.remove_attribute("hidden")
}

fn describe(slider: &HtmlInputElement, sample: &Sample) -> Result<(), JsValue> {
    let root = slider.closest("[data-traffic]")?.ok_or(JsValue::NULL)?;
    let up = root.get_attribute("data-label-upload").unwrap_or_default();
    let down = root
        .get_attribute("data-label-download")
        .unwrap_or_default();
    slider.set_attribute("data-at", &sample.at.to_string())?;
    slider.set_attribute(
        "aria-valuetext",
        &format!(
            "{} · {up} {} · {down} {}",
            clock(sample.at),
            rate(sample.tx),
            rate(sample.rx)
        ),
    )
}

fn inspect(event: &Event, samples: &[Sample]) -> Result<(), JsValue> {
    let Some(target) = event.target().and_then(|e| e.dyn_into::<Element>().ok()) else {
        return Ok(());
    };
    if !target.has_attribute("data-traffic-inspect")
        && !target.class_list().contains("hl-traffic-svg")
    {
        return Ok(());
    }
    let Some(chart) = target.parent_element() else {
        return Ok(());
    };
    let index = match event.type_().as_str() {
        "pointermove" | "pointerdown" => {
            let rect = chart.get_bounding_client_rect();
            let x = js_sys::Reflect::get(event, &"clientX".into())?
                .as_f64()
                .unwrap_or(-1.);
            hit(samples, (x - rect.left()) / rect.width())
        }
        "focusin" | "input" => {
            let slider: HtmlInputElement = target.dyn_into()?;
            let index = slider.value_as_number() as usize;
            if let Some(sample) = samples.get(index) {
                describe(&slider, sample)?;
            }
            Some(index)
        }
        _ => None,
    };
    probe(&chart, samples, index)
}

pub(super) enum Focus {
    Source,
    Sample(u64),
}

pub(super) fn focus(view: &Element) -> Option<Focus> {
    let active = view.owner_document()?.active_element()?;
    if active.matches(".hl-scope summary").ok()? {
        return Some(Focus::Source);
    }
    active.has_attribute("data-traffic-inspect").then_some(())?;
    active
        .get_attribute("data-at")?
        .parse()
        .ok()
        .map(Focus::Sample)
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
        if find_root(view)?.is_some() {
            // Delegation survives replacement of the overview on each poll.
            for name in [
                "pointermove",
                "pointerdown",
                "pointerout",
                "focusin",
                "input",
                "focusout",
            ] {
                let state = traffic.state.clone();
                crate::listen(view, name, move |event| {
                    let _ = inspect(&event, &state.borrow().samples);
                })?;
            }
            traffic.draw(view, None)?;
        }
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

    pub(super) fn draw(&self, view: &Element, focus: Option<Focus>) -> Result<(), JsValue> {
        let Some(root) = find_root(view)? else {
            return Ok(());
        };
        let focused = match focus {
            Some(Focus::Sample(at)) => Some(at),
            Some(Focus::Source) => {
                if let Some(summary) = root.query_selector(".hl-scope summary")? {
                    summary.dyn_into::<HtmlElement>()?.focus()?;
                }
                None
            }
            None => None,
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
        svg_node.remove_attribute("hidden")?;
        empty.set_attribute("hidden", "")?;
        svg_node.set_inner_html(&svg(&state.samples));
        if let Some(axis) = axis {
            axis.remove_attribute("hidden")?;
            let now = axis.get_attribute("data-now").unwrap_or_default();
            axis.set_inner_html(&axis_html(&state.samples, &now, clock));
        }
        if let Some(input) = chart.query_selector("[data-traffic-inspect]")? {
            let slider: HtmlInputElement = input.dyn_into()?;
            let max = state.samples.len() - 1;
            let index = focused.map_or(max, |at| {
                state.samples.partition_point(|s| s.at < at).min(max)
            });
            slider.set_max(&max.to_string());
            slider.set_value(&index.to_string());
            describe(&slider, &state.samples[index])?;
            slider.remove_attribute("hidden")?;
            if focused.is_some() {
                slider.focus()?;
            }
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
        let span_label = if span >= 60 {
            format!("{}m {:02}s", span / 60, span % 60)
        } else {
            format!("{span}s")
        };
        set_text(&root, "[data-traffic-span]", &span_label)?;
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
        assert_eq!(rate(125.), "1.00 kbps");
        assert_eq!(rate(125_000.), "1.00 Mbps");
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
        let chart = svg(&samples);
        assert_eq!(chart.matches(r##"class="hl-fill-tx""##).count(), 1);
        assert_eq!(chart.matches(r##"class="hl-fill-rx""##).count(), 1);
        assert_eq!(chart.matches('v').count(), 4);
        assert!(chart.contains("v-63.75"));
        assert!(chart.contains("v85.00"));
        assert!(!chart.contains("<rect"));
    }

    #[test]
    fn clock_ticks_are_distinct_and_empty_time_has_no_hit_target() {
        let samples = [600_000, 605_000, 610_000].map(|at| Sample { at, rx: 1., tx: 1. });
        assert_eq!(window(&samples), (15_000, 610_000));
        assert!(sample_x(&samples, 600_000) > 980.);
        assert_eq!(sample_x(&samples, 610_000), WIDTH);
        assert_eq!(hit(&samples, 0.2), None);
        assert_eq!(hit(&samples, 0.99), Some(1));
        assert_eq!(hit(&samples, 1.), Some(2));
        assert_eq!(hit(&[], 0.5), None);
        let html = axis_html(&samples, "Now", |_| "2026-12-27 11:18:01".into());
        assert_eq!(html.matches("<span data-traffic-time=").count(), 5);
        assert!(html.contains(r#"data-traffic-time="15000""#));
        assert!(html.contains(r#"data-traffic-time="610000""#));
        assert!(html.contains("<span>Now</span><time>11:18</time>"));
    }

    #[test]
    fn a_gap_has_no_pointer_reading_and_no_interpolated_bars() {
        let samples = [1_000_000, 1_012_000].map(|at| Sample { at, rx: 0., tx: 1. });
        let middle = sample_x(&samples, 1_006_000) / WIDTH;
        assert_eq!(hit(&samples, middle), None);
        assert_eq!(svg(&samples).matches('v').count(), 2);
        assert_eq!(hit(&samples, f64::NAN), None);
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
