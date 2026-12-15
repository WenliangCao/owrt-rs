//! File contents, not arbitrary URLs, reach the editor's CGI. File drops
//! are processed in order so competing reloads cannot cancel later files.
mod fetch;
use crate::{
    changes,
    html::escape,
    listen,
    notice::{self, Kind},
    post, read_text,
};
use js_sys::{Reflect, encode_uri_component};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, DragEvent, Element, File, FileList, HtmlElement, KeyboardEvent};

#[derive(Clone)]
struct Editor {
    view: Element,
    input: Element,
    panel: Element,
    overlay: Element,
}

fn attr(e: &Element, key: &str) -> String {
    e.get_attribute(&format!("data-{key}")).unwrap_or_default()
}
fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}

impl Editor {
    fn label(&self, key: &str) -> String {
        attr(&self.view, key)
    }
    fn failure(&self, code: u16) -> Result<(), JsValue> {
        notice::show(
            &self.view,
            &self.label(if code == 403 { "denied" } else { "failure" }),
            Kind::Plain,
        )
    }
    fn warn(&self, title: &str, detail: &str) -> Result<(), JsValue> {
        notice::timed(&self.view, &self.label(title), detail, Kind::Warning, 7000)
    }
    fn confirm(&self, button: &Element) -> Result<(), JsValue> {
        let title = escape(&self.label("remove"));
        let name = attr(button, "name");
        self.panel.set_attribute("data-name", &name)?;
        self.panel
            .set_attribute("data-seen", &attr(button, "seen"))?;
        self.panel.set_inner_html(&format!(r#"<h4>{title}</h4><div>{}</div><pre>{}</pre><div class="right"><div class="btn" data-action="close">{}</div> <div class="btn danger">{title}</div></div>"#,escape(&self.label("confirm")),escape(&name),escape(&self.label("cancel"))));
        changes::present(&self.overlay, "[data-repo-panel]")
    }
    fn start(&self) -> Option<Batch> {
        if self.view.has_attribute("data-pending") || self.overlay.has_attribute("data-busy") {
            return None;
        }
        self.view.set_attribute("data-pending", "").ok()?;
        Some(Batch {
            editor: self.clone(),
            changed: false,
            files: Vec::new().into_iter(),
        })
    }
    fn add(&self) -> Result<(), JsValue> {
        let value = Reflect::get(&self.input, &"value".into())?
            .as_string()
            .ok_or(JsValue::NULL)?;
        let text = trim(&value);
        if text.is_empty() {
            return Ok(());
        }
        let Some(batch) = self.start() else {
            return Ok(());
        };
        if is_url(text) {
            batch.fetch(text)
        } else {
            // The browser clock names pasted keys, even when the router
            // has not yet synchronized its own clock.
            let name = format!("key_{}", js_sys::Date::now() as u64);
            batch.submit(false, &name, text)
        }
    }
    fn drop_files(&self, list: FileList) -> Result<(), JsValue> {
        if list.length() > 256 {
            return self.failure(400);
        }
        if let Some(mut batch) = self.start() {
            batch.files = (0..list.length())
                .filter_map(|i| list.item(i))
                .collect::<Vec<_>>()
                .into_iter();
            batch.next()?;
        }
        Ok(())
    }
}

fn is_url(data: &str) -> bool {
    data.split_once("://").is_some_and(|(scheme, rest)| {
        (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            && !rest.is_empty()
            && !rest.contains(char::is_whitespace)
    })
}

struct Batch {
    editor: Editor,
    changed: bool,
    files: std::vec::IntoIter<File>,
}

impl Batch {
    fn finish(self) -> Result<(), JsValue> {
        self.editor.view.remove_attribute("data-pending")?;
        if self.changed {
            web_sys::window()
                .ok_or(JsValue::NULL)?
                .location()
                .reload()?;
        }
        Ok(())
    }
    fn next(mut self) -> Result<(), JsValue> {
        for file in self.files.by_ref() {
            if file.size() > 100. * 1024. {
                self.editor.failure(413)?;
                continue;
            }
            let name = file.name();
            let owner = self.editor.clone();
            return read_text(&file, move |text| {
                if let Some(text) = text {
                    let _ = self.submit(false, &name, &text);
                } else {
                    let _ = self.editor.failure(0);
                    let _ = self.next();
                }
            })
            .or_else(|_| abort(&owner));
        }
        self.finish()
    }

    fn submit(self, remove: bool, name: &str, text: &str) -> Result<(), JsValue> {
        if !remove {
            if text.is_empty() {
                return self.next();
            }
            if text.contains("PRIVATE KEY-") || text.contains('\0') {
                self.editor.warn("invalid", &self.editor.label("format"))?;
                return self.next();
            }
        }
        let action = if remove { "remove" } else { "add" };
        let encoded = |value: &str| String::from(encode_uri_component(value));
        let body = format!(
            "token={}&store={}&name={}&{action}={}",
            self.editor.label("token"),
            self.editor.label("store"),
            encoded(name),
            encoded(text)
        );
        let owner = self.editor.clone();
        post(
            "/cgi-bin/luci/admin/system/admin/repokeys",
            &body,
            35000,
            move |code, reply| {
                let _ = self.result(remove, code, &reply);
            },
        )
        .or_else(|_| abort(&owner))
    }

    fn result(mut self, remove: bool, code: u16, reply: &str) -> Result<(), JsValue> {
        let e = &self.editor;
        if remove {
            changes::close(&e.overlay)?
        }
        match (code, reply) {
            (200, "") => self.changed = true,
            (400, "duplicate") => notice::timed(
                &e.view,
                &e.label("add"),
                &e.label("duplicate"),
                Kind::Notice,
                7000,
            )?,
            (400, "invalid") => e.warn("invalid", &e.label("format"))?,
            _ => {
                // Unknown write outcome. No retries or later mutations.
                e.failure(code)?;
                e.view.remove_attribute("data-pending")?;
                return Ok(());
            }
        }
        self.next()
    }
}

fn abort(editor: &Editor) -> Result<(), JsValue> {
    editor.view.remove_attribute("data-pending")?;
    editor.failure(0)
}

fn stabilize(table: &Element) -> Result<(), JsValue> {
    let cells = table.query_selector_all("td.cbi-section-actions > div")?;
    let mut max = 0;
    for i in 0..cells.length() {
        if let Some(node) = cells.item(i) {
            max = max.max(node.unchecked_ref::<HtmlElement>().offset_width())
        }
    }
    if max > 0 {
        table.set_attribute("data-action-col-width", &max.to_string())?;
        for i in 0..cells.length() {
            if let Some(td) = cells.item(i).and_then(|n| n.parent_element()) {
                td.set_attribute("style", &format!("min-width: {max}px; width: {max}px;"))?;
            }
        }
    }
    Ok(())
}

pub(super) fn activate(doc: &Document) -> Result<(), JsValue> {
    let Some(view) = doc.query_selector("[data-repokeys]")? else {
        return Ok(());
    };
    let table = view.query_selector("table")?.ok_or(JsValue::NULL)?;
    stabilize(&table)?;
    let win = web_sys::window().ok_or(JsValue::NULL)?;
    listen(&win, "resize", move |_| {
        let _ = stabilize(&table);
    })?;
    notice::attach(&doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?)?;
    let input = doc.get_element_by_id("key-input").ok_or(JsValue::NULL)?;
    let overlay = changes::overlay(doc)?;
    let panel = doc.create_element("div")?;
    panel.set_class_name("modal");
    panel.set_attribute("role", "dialog")?;
    panel.set_attribute("aria-modal", "true")?;
    panel.set_attribute("data-repo-panel", "")?;
    panel.set_attribute("hidden", "")?;
    overlay.append_child(&panel)?;
    let editor = Editor {
        view: view.clone(),
        input: input.clone(),
        panel: panel.clone(),
        overlay,
    };
    let e = editor.clone();
    listen(&view, "click", move |ev| {
        if let Some(button) = ev.target().and_then(|v| v.dyn_into::<Element>().ok())
            && button.tag_name() == "BUTTON"
            && !button.has_attribute("disabled")
            && !e.view.has_attribute("data-pending")
        {
            let _ = button.unchecked_ref::<HtmlElement>().blur();
            if button.class_list().contains("remove") {
                let _ = e.confirm(&button);
            } else {
                let _ = e.add();
            }
        }
    })?;
    let e = editor.clone();
    listen(&panel, "click", move |ev| {
        if let Some(target) = ev.target().and_then(|v| v.dyn_into::<Element>().ok())
            && target.class_list().contains("danger")
            && let Some(batch) = e.start()
        {
            let _ = batch.submit(true, &attr(&e.panel, "name"), &attr(&e.panel, "seen"));
        }
    })?;
    for event in ["dragover", "drop"] {
        listen(doc, event, |e| e.prevent_default())?;
    }
    if input.has_attribute("disabled") {
        return Ok(());
    }
    let e = editor.clone();
    listen(&input, "keydown", move |ev| {
        if let Some(k) = ev.dyn_ref::<KeyboardEvent>()
            && k.key() == "Enter"
            && (k.ctrl_key() || k.meta_key())
            && !k.is_composing()
            && !k.repeat()
        {
            ev.prevent_default();
            let _ = e.add();
        }
    })?;
    let area = input.closest(".cbi-section-node")?.ok_or(JsValue::NULL)?;
    listen(&area, "dragover", |ev| {
        ev.prevent_default();
        if let Some(d) = ev.dyn_ref::<DragEvent>().and_then(DragEvent::data_transfer) {
            d.set_drop_effect("copy")
        }
    })?;
    listen(&area, "drop", move |ev| {
        ev.prevent_default();
        if let Some(files) = ev
            .dyn_ref::<DragEvent>()
            .and_then(DragEvent::data_transfer)
            .and_then(|d| d.files())
        {
            let _ = editor.drop_files(files);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_single_explicit_web_url_is_a_fetch() {
        for text in ["https://keys.invalid/a", "HTTP://keys.invalid/a?q=z"] {
            assert!(is_url(text));
        }
        for text in [
            "https://",
            "ftp://keys.invalid/a",
            "//keys.invalid/file",
            "https://keys.invalid/a\nfile",
            "x https://keys.invalid",
        ] {
            assert!(!is_url(text));
        }
        assert_eq!(trim("\u{feff} a\t\r\n"), "a");
        assert_eq!(trim("\u{85}"), "\u{85}");
    }
}
