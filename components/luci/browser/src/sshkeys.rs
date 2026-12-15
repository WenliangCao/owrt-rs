//! Keyboard, paste and first-file drop share one public-key edit. The
//! server owns parsing, membership, file preservation and readback.
use crate::{changes, html::escape, listen, notice, post};
use js_sys::{JSON, Reflect, encode_uri_component};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Document, DragEvent, Element, Event, File, FileReader, HtmlElement, KeyboardEvent};

#[derive(Clone)]
struct Editor {
    view: Element,
    input: Element,
    list: Element,
    overlay: Element,
    panel: Element,
}

fn public_line(key: &str) -> bool {
    !key.contains(['\n', '\r', '\0'])
        && !key.contains("PRIVATE KEY-----")
        && key.split_ascii_whitespace().any(|word| {
            matches!(
                word,
                "ssh-ed25519"
                    | "ssh-rsa"
                    | "ssh-dss"
                    | "sk-ssh-ed25519@openssh.com"
                    | "sk-ecdsa-sha2-nistp256@openssh.com"
            ) || word.starts_with("ecdsa-sha2-nistp")
        })
}

fn field(node: &Element) -> Result<String, JsValue> {
    Reflect::get(node, &"value".into())?
        .as_string()
        .ok_or(JsValue::NULL)
}

impl Editor {
    fn label(&self, name: &str) -> String {
        self.view
            .get_attribute(&format!("data-{name}"))
            .unwrap_or_default()
    }
    fn warning(&self, key: &str) -> Result<(), JsValue> {
        let tr = |k| escape(&self.label(k));
        self.panel.set_inner_html(&format!(r#"<h4>{}</h4><div class="alert-message warning">{}</div><div class="right"><div class="btn" data-action="close">{}</div></div>"#,tr("add"),tr(key),tr("close")));
        changes::present(&self.overlay, "[data-ssh-panel]")
    }
    fn confirm(&self, key: &str) -> Result<(), JsValue> {
        let tr = |k| escape(&self.label(k));
        let remove = tr("remove");
        self.panel.set_inner_html(&format!(r#"<h4>{remove}</h4><div>{}</div><pre>{}</pre><div class="right"><div class="btn" data-action="close">{}</div> <div class="btn danger">{remove}</div></div>"#,tr("confirm"),escape(key),tr("cancel")));
        changes::present(&self.overlay, "[data-ssh-panel]")
    }

    fn update(&self, html: &str, added: Option<&str>) -> Result<(), JsValue> {
        let holder = self
            .view
            .owner_document()
            .ok_or(JsValue::NULL)?
            .create_element("div")?;
        holder.set_inner_html(html);
        let input = self
            .list
            .query_selector(".add-item")?
            .ok_or(JsValue::NULL)?;
        while let Some(row) = self.list.first_element_child() {
            if row.is_same_node(Some(&input)) {
                break;
            }
            row.remove();
        }
        while let Some(row) = holder.first_element_child() {
            if added.is_some() && row.get_attribute("data-key").as_deref() == added {
                row.class_list().add_1("flash")?;
            }
            self.list.insert_before(&row, Some(&input))?;
        }
        if let Some(value) = added
            && field(&self.input)?.trim() == value
        {
            Reflect::set(&self.input, &"value".into(), &"".into())?;
        }
        Ok(())
    }

    fn done(&self, code: u16, text: &str, added: Option<&str>) -> Result<(), JsValue> {
        self.view.remove_attribute("data-pending")?;
        if added.is_none() && !self.panel.has_attribute("hidden") {
            changes::close(&self.overlay)?;
        }
        if code == 400 && matches!(text, "duplicate" | "invalid") {
            return self.warning(text);
        }
        if code == 200
            && let Ok(value) = JSON::parse(text)
            && let Some(rows) = Reflect::get(&value, &"rows".into())?.as_string()
            && !rows.is_empty()
        {
            return self.update(&rows, added);
        }
        notice::show(
            &self.view,
            &self.label(if code == 403 { "denied" } else { "failure" }),
            notice::Kind::Plain,
        )
    }

    fn submit(&self, remove: bool, key: &str) -> Result<(), JsValue> {
        let key = key.trim();
        if key.is_empty()
            || self.view.has_attribute("data-pending")
            || self.overlay.has_attribute("data-busy")
        {
            return Ok(());
        }
        // Reject unrelated input before sending a file to the CGI. This
        // is a transport guard, not a substitute for the wire decoder.
        if !remove && !public_line(key) {
            return self.warning("invalid");
        }
        let action = if remove { "remove" } else { "add" };
        let encoded = String::from(encode_uri_component(key));
        let body = format!("token={}&{action}={encoded}", self.label("token"));
        let added = (!remove).then(|| key.to_owned());
        let editor = self.clone();
        self.view.set_attribute("data-pending", "")?;
        if post(
            "/cgi-bin/luci/admin/system/admin/sshkeys",
            &body,
            35_000,
            move |code, reply| {
                let _ = editor.done(code, &reply, added.as_deref());
            },
        )
        .is_err()
        {
            self.view.remove_attribute("data-pending")?;
            notice::show(&self.view, &self.label("failure"), notice::Kind::Plain)?;
        }
        Ok(())
    }
    fn read_file(&self, file: &File) -> Result<(), JsValue> {
        if file.size() > 102400.0 {
            return self.warning("invalid");
        }
        let reader = FileReader::new()?;
        let editor = self.clone();
        let end = Closure::<dyn FnMut(Event)>::once(move |e: Event| {
            let text = e
                .target()
                .and_then(|o| o.dyn_into::<FileReader>().ok())
                .and_then(|r| r.result().ok())
                .and_then(|v| v.as_string());
            if let Some(text) = text {
                let _ = editor.submit(false, &text);
            } else {
                let _ = editor.warning("invalid");
            }
        });
        reader.set_onloadend(Some(end.as_ref().unchecked_ref()));
        reader.read_as_text(file)?;
        let _ = end.into_js_value();
        Ok(())
    }
}

pub(super) fn activate(doc: &Document) -> Result<(), JsValue> {
    let Some(view) = doc.query_selector("[data-sshkeys]")? else {
        return Ok(());
    };
    for event in ["dragover", "drop"] {
        listen(doc, event, |e| e.prevent_default())?;
    }
    let input = view
        .query_selector(".add-item input")?
        .ok_or(JsValue::NULL)?;
    if input.has_attribute("disabled") {
        return Ok(());
    }
    notice::attach(&doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?)?;
    let list = view.query_selector(".cbi-dynlist")?.ok_or(JsValue::NULL)?;
    let overlay = changes::overlay(doc)?;
    let panel = doc.create_element("div")?;
    panel.set_class_name("modal");
    panel.set_attribute("data-ssh-panel", "")?;
    panel.set_attribute("role", "dialog")?;
    panel.set_attribute("aria-modal", "true")?;
    panel.set_attribute("hidden", "")?;
    overlay.append_child(&panel)?;
    let editor = Editor {
        input: input.clone(),
        list: list.clone(),
        view,
        overlay,
        panel: panel.clone(),
    };
    let owner = editor.clone();
    listen(&input, "keydown", move |e| {
        if let Some(k) = e.dyn_ref::<KeyboardEvent>()
            && k.key() == "Enter"
            && !k.is_composing()
            && !k.repeat()
            && let Ok(value) = field(&owner.input)
        {
            e.prevent_default();
            let _ = owner.submit(false, &value);
        }
    })?;
    let owner = editor.clone();
    listen(&list, "click", move |e| {
        if owner.view.has_attribute("data-pending") {
            return;
        }
        let Some(target) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return;
        };
        if let Ok(Some(item)) = target.closest(".item[data-key]")
            && let Some(key) = item.get_attribute("data-key")
        {
            let _ = owner.confirm(&key);
        } else if target.tag_name() == "BUTTON"
            && let Ok(value) = field(&owner.input)
        {
            let _ = target.unchecked_ref::<HtmlElement>().blur();
            let _ = owner.submit(false, &value);
        }
    })?;
    let owner = editor.clone();
    listen(&panel, "click", move |e| {
        if let Some(target) = e.target().and_then(|t| t.dyn_into::<Element>().ok())
            && target.class_list().contains("danger")
            && let Ok(Some(node)) = owner.panel.query_selector("pre")
            && let Some(key) = node.text_content()
        {
            let _ = owner.submit(true, &key);
        }
    })?;
    listen(&list, "dragover", move |e| {
        e.prevent_default();
        if let Some(d) = e.dyn_ref::<DragEvent>().and_then(DragEvent::data_transfer) {
            d.set_drop_effect("copy");
        }
    })?;
    listen(&list, "drop", move |e| {
        e.prevent_default();
        if let Some(file) = e
            .dyn_ref::<DragEvent>()
            .and_then(DragEvent::data_transfer)
            .and_then(|d| d.files())
            .and_then(|files| files.item(0))
        {
            let _ = editor.read_file(&file);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::public_line;
    #[test]
    fn unrelated_or_multiline_uploads_stay_in_the_browser() {
        assert!(public_line(r#"from="a, b" ssh-ed25519 blob comment"#));
        assert!(!public_line("not a public key"));
        assert!(!public_line("ssh-ed25519 x\nssh-ed25519 y"));
        assert!(!public_line("-----BEGIN PRIVATE KEY----- ssh-ed25519"));
    }
}
