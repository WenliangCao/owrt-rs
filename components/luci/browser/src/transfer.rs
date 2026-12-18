//! Shared Bootstrap file picker and upload meter. The file remains a Blob,
//! not an in-memory copy inside Wasm. The caller owns confirmation policy.
use crate::{amount::bytes, listen};
use js_sys::Array;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    Blob, Element, File, HtmlElement, HtmlInputElement, ProgressEvent, XmlHttpRequest,
    XmlHttpRequestUpload,
};
pub(super) fn file(panel: &Element) -> Result<File, JsValue> {
    panel
        .query_selector("input[type=file]")?
        .ok_or(JsValue::NULL)?
        .dyn_into::<HtmlInputElement>()?
        .files()
        .and_then(|files| files.item(0))
        .ok_or(JsValue::NULL)
}
pub(super) fn selected(panel: &Element, name: &str, size: &str) -> Result<(), JsValue> {
    let button = panel
        .query_selector("button.important")?
        .ok_or(JsValue::NULL)?;
    let Ok(file) = file(panel) else {
        return button.set_attribute("disabled", "");
    };
    let path = file.name();
    let display = path.rsplit(['/', '\\']).next().unwrap_or_default();
    let body = panel.query_selector("p")?.ok_or(JsValue::NULL)?;
    let doc = body.owner_document().ok_or(JsValue::NULL)?;
    let items = doc.create_element("ul")?;
    for (key, value) in [(name, display), (size, &bytes(file.size() as i64))] {
        let item = doc.create_element("li")?;
        item.set_text_content(Some(&format!("{key}: {value}")));
        items.append_child(&item)?;
    }
    body.set_text_content(None);
    body.append_child(&items)?;
    button.remove_attribute("disabled")?;
    button.dyn_into::<HtmlElement>()?.focus()
}
pub(super) fn body(prefix: String, file: &File) -> Result<Blob, JsValue> {
    Blob::new_with_blob_sequence(&Array::of2(&prefix.into(), file.as_ref()))
}
pub(super) fn meter(
    xhr: &XmlHttpRequest,
    bar: Element,
    notify: impl Fn(&str) + 'static,
) -> Result<XmlHttpRequestUpload, JsValue> {
    xhr.set_request_header("Content-Type", "application/octet-stream")?;
    let upload = xhr.upload()?;
    let fill = bar.first_element_child().ok_or(JsValue::NULL)?;
    listen(&upload, "progress", move |event| {
        if let Some(p) = event.dyn_ref::<ProgressEvent>()
            && p.length_computable()
            && p.total() > 0.
        {
            let amount = format!("{:.2}%", 100. * p.loaded() / p.total());
            notify(&amount);
            let _ = bar.set_attribute("title", &amount);
            let _ = fill.set_attribute("style", &format!("width:{amount}"));
        }
    })?;
    Ok(upload)
}
