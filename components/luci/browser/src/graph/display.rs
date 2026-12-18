//! Render into the page-owned template only. Each panel scopes the SVG
//! IDs because the original theme repeats them between interfaces.
use super::{
    History, Mode, find,
    window::{self, STEP},
};
use js_sys::Number;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element};

const MINUTE: usize = STEP * 60;
const SVG: &str = "http://www.w3.org/2000/svg";

fn grid(doc: &Document, svg: &Element, width: usize) -> Result<(), JsValue> {
    for x in (width % MINUTE..width).step_by(MINUTE) {
        let mark = doc.create_element_ns(Some(SVG), "line")?;
        mark.set_attribute("x1", &x.to_string())?;
        mark.set_attribute("x2", &x.to_string())?;
        mark.set_attribute("y1", "0")?;
        mark.set_attribute("y2", "100%")?;
        mark.set_attribute("style", "stroke:black;stroke-width:0.1")?;
        svg.append_child(&mark)?;
        let text = doc.create_element_ns(Some(SVG), "text")?;
        text.set_attribute("x", &(x + 5).to_string())?;
        text.set_attribute("y", "15")?;
        text.set_attribute(
            "style",
            "fill:#eee; font-size:9pt; font-family:sans-serif; text-shadow:1px 1px 1px #000",
        )?;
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
    let nodes = container.query_selector_all("svg")?;
    for i in 0..nodes.length() {
        let svg = nodes.item(i).ok_or(JsValue::NULL)?.dyn_into::<Element>()?;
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
            Self::Signal(unit) => format!(
                "{} {unit}",
                if n == 0.0 { 0.0 } else { (n - 100.0).floor() }
            ),
            Self::Phy(unit) => format!("{} {unit}", fixed(n)),
        }
    }

    fn cell(self, target: &Element, n: f64, missing: bool) -> Result<(), JsValue> {
        let text = match self {
            Self::Count => n.floor().to_string(),
            Self::Load => fixed(n / 100.0),
            Self::Traffic => {
                let (bits, bytes) = rate(n);
                target.set_text_content(Some(&bits));
                let br = target
                    .owner_document()
                    .ok_or(JsValue::NULL)?
                    .create_element("br")?;
                target.append_child(&br)?;
                target.insert_adjacent_text("beforeend", &bytes)?;
                return Ok(());
            }
            Self::Signal(unit) => {
                format!("{} {unit}", if missing { 0.0 } else { (n - 100.0).floor() })
            }
            Self::Phy(unit) => format!("{} {unit}", n.floor()),
        };
        target.set_text_content(Some(&text));
        Ok(())
    }
}

pub(super) fn draw(root: &Element, mode: Mode, series: &History) -> Result<(), JsValue> {
    let info = [0, 1, 2].map(|i| series.values(i));
    let charts = root.query_selector_all("svg")?;
    let plot = |index: u32, scale: Scale<'_>, lines: &[(usize, &str)]| -> Result<(), JsValue> {
        let svg = charts
            .item(index)
            .ok_or(JsValue::NULL)?
            .dyn_into::<Element>()?;
        let ceiling = window::axis(lines.iter().map(|&(i, _)| info[i][2]).fold(0.0, f64::max));
        for &(i, id) in lines {
            find(&svg, &format!("#{id}"))?.set_attribute("points", &series.points(i, ceiling))?;
            for (key, value) in ["cur", "avg", "peak"].into_iter().zip(info[i]) {
                let cell = if matches!(mode, Mode::Load | Mode::Conntrack) {
                    let id = if id == "other" { "otr" } else { id };
                    format!("#lb_{id}_{key}")
                } else {
                    format!("#{id}_bw_{key}")
                };
                scale.cell(
                    &find(root, &cell)?,
                    value,
                    key == "cur" && !series.started(),
                )?;
            }
        }
        for part in [25, 50, 75] {
            let label = scale.label(ceiling * (f64::from(part) / 100.0));
            find(&svg, &format!("#label_{part}"))?.set_text_content(Some(&label));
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
