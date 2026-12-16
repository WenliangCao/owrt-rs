//! The form and displayed SVG stay in the browser. In particular,
//! looking at a QR code is not a request to stage or apply a key.
mod encode;
use super::{child, items, value, widgets};
use encode::{Level, svg};
use js_sys::{Function, Reflect};
use std::fmt::Write as _;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::Element;

fn payload(ssid: &str, kind: &str, key: &str, hidden: bool) -> String {
    let mut text = String::from("WIFI:");
    if !key.is_empty() {
        text += "T:WPA;"
    }
    match kind {
        "sae" => text += "R:0;",
        mode if mode.starts_with("wpa3") => text += "R:2;",
        "owe" => text += "R:3;",
        _ => {}
    }
    text += "S:";
    text += ssid;
    text += ";";
    if hidden {
        text += "H:true;"
    }
    if !key.is_empty() {
        text += "P:";
        for b in key.bytes() {
            if matches!(b,0x20..=0x3a|0x3c..=0x7e) {
                text.push(b as char)
            } else {
                let _ = write!(text, "%{b:02X}");
            }
        }
        text += ";";
    }
    text += ";";
    text
}

pub(super) fn icon(panel: &Element) -> Result<(), JsValue> {
    if let Some(button) = panel.query_selector(".qr-code[data-op=qr]")? {
        button.insert_adjacent_html(
            "afterbegin",
            &svg("openwrt.org", Level::Low, 1).ok_or(JsValue::NULL)?,
        )?;
    }
    Ok(())
}

pub(super) fn draw(panel: &Element) -> Result<(), JsValue> {
    let code = child(panel, ".qr-code-display .qr-code")?;
    let ecc = value(&child(panel, "[data-name=ecc] select")?)?;
    let previous = code.get_attribute("data-ecc");
    if previous.as_deref() == Some(ecc.as_str()) {
        return Ok(());
    }
    let level = Level::parse(&ecc).ok_or(JsValue::NULL)?;
    let text = child(panel, ".wifi-qr-code-content")?;
    let content = text.text_content().ok_or(JsValue::NULL)?;
    code.set_inner_html(&svg(&content, level, 4).ok_or(JsValue::NULL)?);
    // The first SVG has intrinsic dimensions; the handler scales each
    // newly rendered code to the available width after an ECC change.
    if previous.is_some() {
        child(&code, "svg")?.set_attribute("style", "width: 100%; height: auto;")?;
    }
    // Only a new QR render invalidates the previous text selection.
    text.set_text_content(Some(&content));
    code.set_attribute("data-ecc", &ecc)
}

pub(super) fn open(panel: &Element) -> Result<(), JsValue> {
    let read = |query| child(panel, query).and_then(|widget| value(&widget));
    let key = panel
        .query_selector("[data-name=_wpa_key]:not(.hidden) input")?
        .as_ref()
        .map(value)
        .transpose()?
        .unwrap_or_default();
    let text = payload(
        &read("[data-name=ssid] input")?,
        &read("[data-name=encryption] select")?,
        &key,
        widgets::checked(&child(panel, "[data-name=hidden] input")?)?,
    );
    let template = child(panel, "template[data-qr]")?;
    for old in items(panel, ":scope > .cbi-map,:scope > .button-row")? {
        old.set_attribute("style", "display:none")?;
    }
    child(panel, "h4 span[data-qr]")?.remove_attribute("hidden")?;
    panel.insert_adjacent_html("beforeend", &template.inner_html())?;
    child(panel, ".wifi-qr-code-content")?.set_text_content(Some(&text));
    draw(panel)
}

pub(super) fn back(panel: &Element) -> Result<(), JsValue> {
    for node in items(panel, ":scope > .wireless-qr")? {
        node.remove()
    }
    child(panel, "h4 span[data-qr]")?.set_attribute("hidden", "")?;
    for old in items(panel, ":scope > .cbi-map,:scope > .button-row")? {
        old.remove_attribute("style")?;
    }
    Ok(())
}

pub(super) fn select(text: &Element) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let method = |v: &JsValue, k: &str| Reflect::get(v, &k.into())?.dyn_into::<Function>();
    let selection = method(&window, "getSelection")?.call0(&window)?;
    method(&selection, "selectAllChildren")?
        .call1(&selection, text)
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_payload_keeps_the_original_ssid_and_escapes_key_octets_only() {
        assert_eq!(payload("A;B", "none", "", false), "WIFI:S:A;B;;");
        assert_eq!(payload("网", "owe", "", true), "WIFI:R:3;S:网;H:true;;");
        assert_eq!(
            payload("network", "sae", "synthetic; ä%", true),
            "WIFI:T:WPA;R:0;S:network;H:true;P:synthetic%3B %C3%A4%;;"
        );
        // The upstream encoder preserves a literal percent sign, even
        // when it is followed by two hex digits. These are not URLs.
        assert_eq!(
            payload("network", "sae", "%20 #;![]:", true),
            "WIFI:T:WPA;R:0;S:network;H:true;P:%20 #%3B![]:;;"
        );
        assert_eq!(
            payload("network", "sae", "\u{1}x#%40", true),
            "WIFI:T:WPA;R:0;S:network;H:true;P:%01x#%40;;"
        );
        assert_eq!(payload("lab", "wpa3-mixed", "", false), "WIFI:R:2;S:lab;;");
    }
}
