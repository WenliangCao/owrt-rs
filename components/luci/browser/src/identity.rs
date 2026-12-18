//! Router password. Keep only DOM handles across events, never a draft
//! or a password in attributes, locations, Rust strings or storage.
use crate::{
    listen,
    notice::{self, Kind},
    request,
};
use js_sys::{JsString, Object, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlElement, KeyboardEvent, UrlSearchParams};

#[derive(PartialEq, Debug)]
enum Strength {
    Short,
    Weak,
    Medium,
    Strong,
}

// This is a rendering hint, not policy. Match LuCI's JavaScript regexes:
// UTF-16 length, ASCII character classes, underscore is a word character.
fn strength(units: impl Iterator<Item = u16>) -> Strength {
    let (mut upper, mut lower, mut number, mut symbol) = (false, false, false, false);
    let mut run = 0;
    let mut enough = false;
    let mut multiline = false;
    for c in units {
        if matches!(c, 10 | 13 | 0x2028 | 0x2029) {
            run = 0;
            multiline = true;
            continue;
        }
        run += 1;
        enough |= run >= 6;
        match u8::try_from(c) {
            Ok(b'A'..=b'Z') => upper = true,
            Ok(b'a'..=b'z') => lower = true,
            Ok(b'0'..=b'9') => number = true,
            Ok(b'_') => (),
            _ => symbol = true,
        }
    }
    if !enough {
        Strength::Short
    } else if !multiline && run >= 8 && upper && lower && number && symbol {
        Strength::Strong
    } else if !multiline && run >= 7 && u8::from(upper) + u8::from(lower) + u8::from(number) >= 2 {
        Strength::Medium
    } else {
        Strength::Weak
    }
}

#[derive(Clone)]
struct Form {
    view: Element,
    first: Element,
    second: Element,
    description: Element,
    save: Element,
}

fn value(node: &Element) -> Result<JsString, JsValue> {
    Reflect::get(node, &"value".into())?.dyn_into()
}

impl Form {
    fn message(&self, key: &str) -> String {
        self.view
            .get_attribute(&format!("data-{key}"))
            .unwrap_or_default()
    }
    fn hint(&self) -> Result<(), JsValue> {
        let text = value(&self.first)?;
        if text.length() == 0 {
            return Ok(());
        }
        let (key, color) = match strength((0..text.length()).map(|i| text.char_code_at(i) as u16)) {
            Strength::Short => ("short", "red"),
            Strength::Weak => ("weak", "red"),
            Strength::Medium => ("medium", "orange"),
            Strength::Strong => ("strong", "green"),
        };
        let label = self
            .view
            .owner_document()
            .ok_or(JsValue::NULL)?
            .create_element("span")?;
        label.set_attribute("style", &format!("color:{color}"))?;
        label.set_text_content(Some(&self.message(key)));
        self.description
            .set_text_content(Some(&format!("{}: ", self.message("strength"))));
        self.description.append_child(&label)?;
        Ok(())
    }
    fn busy(&self, pending: bool) -> Result<(), JsValue> {
        for node in [&self.first, &self.second, &self.save] {
            if pending {
                node.set_attribute("disabled", "")?;
            } else {
                node.remove_attribute("disabled")?;
            }
        }
        self.save
            .class_list()
            .toggle_with_force("spinning", pending)?;
        Ok(())
    }
    fn finish(&self, status: u16, reply: &str) -> Result<(), JsValue> {
        self.busy(false)?;
        for input in [&self.first, &self.second] {
            input.set_attribute("type", "password")?;
            Reflect::set(input, &"value".into(), &"".into())?;
        }
        self.description.set_text_content(None);
        let (key, kind) = match (status, reply) {
            (200, "true") => ("success", Kind::Info),
            (0, _) | (504, _) => ("unknown", Kind::Danger),
            _ => ("failure", Kind::Danger),
        };
        notice::show(&self.view, &self.message(key), kind)
    }
    fn submit(&self) -> Result<(), JsValue> {
        if self.save.has_attribute("disabled") {
            return Ok(());
        }
        // JSONMap.save rerenders the controls even before validation
        // feedback. Drop their focus without copying values to markup.
        for node in [&self.second, &self.save] {
            node.unchecked_ref::<HtmlElement>().blur()?;
        }
        let first = value(&self.first)?;
        self.first.set_attribute("type", "password")?;
        self.second.set_attribute("type", "password")?;
        if first.length() == 0 {
            self.description.set_text_content(None);
            return Ok(());
        }
        if first != value(&self.second)? {
            self.hint()?;
            return notice::show(&self.view, &self.message("mismatch"), Kind::Danger);
        }
        let fields = Object::new();
        Reflect::set(&fields, &"token".into(), &self.message("token").into())?;
        Reflect::set(&fields, &"password".into(), &first)?;
        let body = UrlSearchParams::new_with_record_from_str_to_str(&fields)?;
        let form = self.clone();
        self.busy(true)?;
        if request(
            "/cgi-bin/luci/admin/system/admin/password",
            35_000,
            move |status, reply| {
                let _ = form.finish(status, &reply);
            },
            |xhr| xhr.send_with_opt_url_search_params(Some(&body)),
        )
        .is_err()
        {
            self.finish(0, "")?;
        }
        Ok(())
    }
}

pub(super) fn activate(doc: &Document) -> Result<(), JsValue> {
    let Some(view) = doc.query_selector("[data-identity]")? else {
        return Ok(());
    };
    let find = |selector: &str| view.query_selector(selector)?.ok_or(JsValue::NULL);
    let form = Form {
        first: find("[data-name=pw1] input")?,
        second: find("[data-name=pw2] input")?,
        description: find(".cbi-value-description")?,
        save: find(".cbi-button-save")?,
        view: view.clone(),
    };
    notice::attach(&doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?)?;
    for input in [&form.first, &form.second] {
        let button = input.next_element_sibling().ok_or(JsValue::NULL)?;
        let field = input.clone();
        listen(&button, "click", move |_| {
            let revealed = field.get_attribute("type").as_deref() == Some("text");
            let _ = field.set_attribute("type", if revealed { "password" } else { "text" });
        })?;
    }
    if form.save.has_attribute("disabled") {
        return Ok(());
    }
    for event in ["keyup", "blur", "change"] {
        let editor = form.clone();
        listen(&form.first, event, move |_| {
            let _ = editor.hint();
        })?;
    }
    let editor = form.clone();
    listen(&form.second, "keydown", move |e| {
        if let Some(k) = e.dyn_ref::<KeyboardEvent>()
            && k.key() == "Enter"
            && !k.is_composing()
            && !k.repeat()
        {
            e.prevent_default();
            let _ = editor.submit();
        }
    })?;
    let save = form.save.clone();
    listen(&save, "click", move |_| {
        let _ = form.submit();
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn javascript_classes_and_length() {
        for (s, expected) in [
            ("Aa1!a", Strength::Short),
            ("Aa1!aa", Strength::Weak),
            ("Aa1!aaa", Strength::Medium),
            ("Aa1_aaaa", Strength::Medium),
            ("Aa1!aaaa", Strength::Strong),
            ("Aa1aaa🦀", Strength::Strong),
            ("Aa1aaa🦀\u{2028}", Strength::Weak),
            ("Aa1\u{2029}aaa", Strength::Short),
            ("äë🌊abc", Strength::Weak),
            ("123456a", Strength::Medium),
        ] {
            assert_eq!(strength(s.encode_utf16()), expected);
        }
    }
}
