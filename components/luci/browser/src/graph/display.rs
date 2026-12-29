//! Render into the page-owned template only. Each panel scopes the SVG
//! IDs because the original theme repeats them between interfaces.
use super::{
    History, Mode, find,
    window::{self, STEP},
};
use js_sys::Number;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, HtmlElement, HtmlInputElement};

const MINUTE: usize = STEP * 60;
const SVG: &str = "http://www.w3.org/2000/svg";

fn grid(doc: &Document, svg: &Element, width: usize) -> Result<(), JsValue> {
    for x in (width % MINUTE..width).step_by(MINUTE) {
        let mark = doc.create_element_ns(Some(SVG), "line")?;
        let at = format!("{:.2}%", 100. * x as f64 / width as f64);
        mark.set_attribute("x1", &at)?;
        mark.set_attribute("x2", &at)?;
        mark.set_attribute("y1", "0")?;
        mark.set_attribute("y2", "100%")?;
        svg.append_child(&mark)?;
        let text = doc.create_element_ns(Some(SVG), "text")?;
        text.set_attribute("x", &at)?;
        text.set_attribute("dx", "5")?;
        text.set_attribute("y", "15")?;
        text.set_text_content(Some(&format!("{}m", (width - x) / MINUTE)));
        svg.append_child(&text)?;
    }
    Ok(())
}

pub(super) fn initialize(
    doc: &Document,
    container: &Element,
    width: usize,
    caption: &str,
) -> Result<(), JsValue> {
    let nodes = container.query_selector_all(".rt-graph > svg")?;
    for i in 0..nodes.length() {
        let svg = nodes.item(i).ok_or(JsValue::NULL)?.dyn_into::<Element>()?;
        find(&svg, ".rt-series")?
            .set_attribute("viewBox", &format!("0 0 {width} {}", window::HEIGHT))?;
        grid(doc, &svg, width)?;
    }
    let scales = container.query_selector_all("small")?;
    for i in 0..scales.length() {
        scales
            .item(i)
            .ok_or(JsValue::NULL)?
            .set_text_content(Some(caption));
    }
    Ok(())
}

fn fixed(n: f64) -> String {
    Number::from(n)
        .to_fixed(2)
        .ok()
        .and_then(|n| n.as_string())
        .unwrap_or_default()
}

// The unit boundary is strict (>1024, not >=). The bit value is based
// on the rounded bytes, not on a second rounding of the original input.
pub(super) fn binary(mut value: f64) -> String {
    let mut prefix = None;
    for unit in ['K', 'M', 'G', 'T', 'P', 'E'] {
        if value <= 1024.0 {
            break;
        }
        value /= 1024.0;
        prefix = Some(unit);
    }
    match prefix {
        None => format!("{value} "),
        Some(unit) => format!("{} {unit}i", fixed(value)),
    }
}

fn rate(n: f64) -> (String, String) {
    let bytes = fixed(n).parse::<f64>().unwrap_or(0.0);
    (
        format!("{}bit/s", binary(bytes * 8.0)),
        format!("({}B/s)", binary(bytes)),
    )
}

#[derive(Clone, Copy)]
enum Scale<'a> {
    Count,
    Load,
    Traffic,
    Signal(&'a str),
    Phy(&'a str),
}

impl Scale<'_> {
    fn label(self, n: f64) -> String {
        match self {
            Self::Count => n.floor().to_string(),
            Self::Load => fixed(n / 100.0),
            Self::Traffic => {
                let (bits, bytes) = rate(n);
                format!("{bits} {bytes}")
            }
            Self::Signal(unit) => format!("{} {unit}", (n - window::DBM_OFFSET).floor()),
            Self::Phy(unit) => format!("{} {unit}", fixed(n)),
        }
    }

    fn cell(self, target: &Element, n: f64) {
        let text = match self {
            Self::Signal(_) | Self::Phy(_) if n == 0.0 => "—".into(),
            Self::Traffic => {
                let (bits, bytes) = rate(n);
                format!("{bits}\n{bytes}")
            }
            Self::Phy(unit) => format!("{} {unit}", (n * 1000.).round() / 1000.),
            _ => self.label(n),
        };
        target.set_text_content(Some(&text));
    }
}

pub(super) fn draw(
    root: &Element,
    mode: Mode,
    series: &History,
    failed: bool,
) -> Result<(), JsValue> {
    let info = [0, 1, 2].map(|i| {
        if mode == Mode::Wireless {
            series.radio_values(i)
        } else {
            series.values(i)
        }
    });
    let charts = root.query_selector_all(".rt-graph > svg")?;
    let plot = |index: u32, scale: Scale<'_>, lines: &[(usize, &str)]| -> Result<(), JsValue> {
        let svg = charts
            .item(index)
            .ok_or(JsValue::NULL)?
            .dyn_into::<Element>()?;
        let panel = svg.closest(".rt-plot")?.ok_or(JsValue::NULL)?;
        let status = if failed {
            "error"
        } else if series.len() == 0 {
            "empty"
        } else {
            "ready"
        };
        panel.set_attribute("data-state", status)?;
        // Retain the previous graph on transport errors. Initial collection
        // and a single baseline row do not establish a measured zero.
        if status != "ready" {
            return Ok(());
        }
        let peak = lines.iter().map(|&(i, _)| info[i][2]).fold(0.0, f64::max);
        let ceiling = if matches!(scale, Scale::Signal(_)) {
            window::DBM_OFFSET
        } else {
            window::axis(peak)
        };
        for &(i, id) in lines {
            let line = find(&svg, &format!("#{id}"))?;
            if mode == Mode::Interface {
                line.set_attribute("d", &series.bars(i, ceiling))?;
            } else if mode == Mode::Wireless {
                line.set_attribute("d", &series.radio_path(i, ceiling))?;
            } else {
                line.set_attribute("points", &series.points(i, ceiling))?;
            }
            for (key, value) in ["cur", "avg", "peak"].into_iter().zip(info[i]) {
                let cell = if matches!(mode, Mode::Load | Mode::Conntrack) {
                    let id = if id == "other" { "otr" } else { id };
                    format!("#lb_{id}_{key}")
                } else {
                    format!("#{id}_bw_{key}")
                };
                scale.cell(&find(root, &cell)?, value);
            }
        }
        if mode == Mode::Wireless && peak == 0.0 {
            panel.set_attribute("data-state", "empty")?;
        } else if mode == Mode::Interface {
            let graph = svg.parent_element().ok_or(JsValue::NULL)?;
            let slider: HtmlInputElement = find(&graph, "[data-sample]")?.dyn_into()?;
            let start = series.first();
            let max = start + (series.len() - 1);
            slider.set_max(&max.to_string());
            slider.set_min(&start.to_string());
            slider.remove_attribute("hidden")?;
            if slider.matches(":focus")? {
                inspect(
                    &graph,
                    series,
                    (slider.value_as_number() as usize).checked_sub(start),
                )?;
            } else {
                slider.set_value(&max.to_string());
                slider.remove_attribute("aria-valuetext")?;
                if let Some(x) = graph
                    .get_attribute("data-position")
                    .and_then(|s| s.parse().ok())
                {
                    inspect(&graph, series, series.hit(x))?;
                }
            }
        } else {
            for part in [25, 50, 75] {
                let label = scale.label(ceiling * (f64::from(part) / 100.0));
                find(&svg, &format!("#label_{part}"))?.set_text_content(Some(&label));
            }
        }
        Ok(())
    };
    match mode {
        Mode::Load => plot(
            0,
            Scale::Load,
            &[(0, "load01"), (1, "load05"), (2, "load15")],
        ),
        Mode::Conntrack => plot(0, Scale::Count, &[(0, "udp"), (1, "tcp"), (2, "other")]),
        Mode::Interface => plot(0, Scale::Traffic, &[(0, "rx"), (1, "tx")]),
        Mode::Wireless => {
            let view = root.closest("#view")?.ok_or(JsValue::NULL)?;
            let signal = view.get_attribute("data-signal").ok_or(JsValue::NULL)?;
            let rate = view.get_attribute("data-rate").ok_or(JsValue::NULL)?;
            plot(0, Scale::Signal(&signal), &[(0, "rssi"), (1, "noise")])?;
            plot(1, Scale::Phy(&rate), &[(2, "rate")])
        }
    }
}

pub(super) fn inspect(
    graph: &Element,
    series: &History,
    index: Option<usize>,
) -> Result<(), JsValue> {
    let bubble = find(graph, ".hl-chart-probe")?;
    let Some(([rx, tx, _], fraction)) = index.and_then(|i| series.sample(i)) else {
        return bubble.set_attribute("hidden", "");
    };
    let up = rate(tx).0;
    let down = rate(rx).0;
    if let Some(el) = graph.dyn_ref::<HtmlElement>() {
        el.style()
            .set_property("--sample-x", &format!("{:.2}%", fraction * 100.))?;
    }
    bubble.set_attribute("data-side", if fraction > 0.5 { "left" } else { "right" })?;
    find(&bubble, ".blue")?.set_text_content(Some(&format!("↑ {up}")));
    find(&bubble, ".green")?.set_text_content(Some(&format!("↓ {down}")));
    if let Some(slider) = graph.query_selector("[data-sample]:focus")? {
        slider.set_attribute("aria-valuetext", &format!("↑ {up} · ↓ {down}"))?;
    }
    bubble.remove_attribute("hidden")
}
