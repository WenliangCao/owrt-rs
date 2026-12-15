//! The CGI supplies only translated markup. The browser owns a bounded
//! sample window; ubus still checks the authenticated caller for each tick.
mod window;

use crate::{post_as, status::Poll};
use js_sys::{Array, Number, Reflect};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, HtmlElement};
use window::{History, STEP};

const LOAD: &str = r#"{"jsonrpc":"2.0","id":1,"method":"call","params":["00000000000000000000000000000000","luci","getRealtimeStats",{"mode":"load"}]}"#;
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

fn history(text: &str) -> Result<Array, JsValue> {
    let reply = js_sys::JSON::parse(text)?;
    let status: Array = Reflect::get(&reply, &"result".into())?.dyn_into()?;
    if status.get(0).as_f64() != Some(0.0) {
        return Err(JsValue::NULL);
    }
    Reflect::get(&status.get(1), &"result".into())?.dyn_into()
}

fn numbers(row: JsValue) -> Option<[f64; 4]> {
    let a: Array = row.dyn_into().ok()?;
    Some([
        a.get(0).as_f64()?,
        a.get(1).as_f64()?,
        a.get(2).as_f64()?,
        a.get(3).as_f64()?,
    ])
}

fn decimal(value: f64) -> String {
    Number::from(value / 100.0)
        .to_fixed(2)
        .ok()
        .and_then(|n| n.as_string())
        .unwrap_or_default()
}

fn draw(view: &Element, series: &History) -> Result<(), JsValue> {
    let values = [0, 1, 2].map(|i| series.values(i));
    let ceiling = window::axis(values.iter().map(|v| v[2]).fold(0.0, f64::max));
    let find = |id: &str| view.query_selector(id)?.ok_or(JsValue::NULL);
    for (channel, id) in ["load01", "load05", "load15"].into_iter().enumerate() {
        find(&format!("#{id}"))?.set_attribute("points", &series.points(channel, ceiling))?;
        for (key, value) in ["cur", "avg", "peak"].into_iter().zip(values[channel]) {
            find(&format!("#lb_{id}_{key}"))?.set_text_content(Some(&decimal(value)));
        }
    }
    for part in [25, 50, 75] {
        find(&format!("#label_{part}"))?
            .set_text_content(Some(&decimal(ceiling * (f64::from(part) / 100.0))));
    }
    Ok(())
}

pub(super) fn attach(
    doc: &Document,
    view: &Element,
    state: Rc<Poll>,
) -> Result<impl FnMut() + use<>, JsValue> {
    let width = view
        .dyn_ref::<HtmlElement>()
        .ok_or(JsValue::NULL)?
        .offset_width()
        .saturating_sub(2)
        .max(1) as usize;
    grid(
        doc,
        &view.query_selector("svg")?.ok_or(JsValue::NULL)?,
        width,
    )?;
    let caption = view
        .get_attribute("data-window")
        .ok_or(JsValue::NULL)?
        .replacen("%d", &(width / MINUTE).to_string(), 1)
        .replacen("%d", "3", 1);
    view.query_selector("#scale")?
        .ok_or(JsValue::NULL)?
        .set_text_content(Some(&caption));
    let view = view.clone();
    let series = Rc::new(RefCell::new(History::new(width)));
    Ok(move || {
        if !state.request(false) {
            return;
        }
        let poll = state.clone();
        let series = series.clone();
        let view = view.clone();
        let result = post_as(
            "/cgi-bin/luci/admin/ubus",
            "application/json",
            LOAD,
            10000,
            move |code, text| {
                if !poll.finish() {
                    return;
                }
                let mut series = series.borrow_mut();
                if code == 200
                    && let Ok(rows) = history(&text)
                {
                    series.ingest(rows.iter().filter_map(numbers));
                }
                let _ = draw(&view, &series);
            },
        );
        if result.is_err() {
            state.finish();
        }
    })
}
