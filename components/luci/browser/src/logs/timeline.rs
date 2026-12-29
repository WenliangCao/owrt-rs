//! Present the already filtered textarea, in its original order. The list
//! and its page index each allocate at most one viewport of controls.
use super::{Reader, element, listen};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement};

// Keep unfamiliar file output intact. An elapsed kernel timestamp has no
// date. A formatted system timestamp may include a locale or time zone.
fn fields(line: &str) -> (&str, &str, &str) {
    let Some((stamp, body)) = line.strip_prefix('[').and_then(|s| s.split_once(']')) else {
        return ("", "", line);
    };
    let body = body.trim_start();
    let (source, message) = body
        .split_once(": ")
        .filter(|(tag, _)| {
            tag.split_once('.').is_some_and(|(facility, level)| {
                !facility.is_empty()
                    && facility.bytes().all(|b| b.is_ascii_alphanumeric())
                    && matches!(
                        level,
                        "emerg" | "alert" | "crit" | "err" | "warn" | "notice" | "info" | "debug"
                    )
            })
        })
        .unwrap_or(("", body));
    (stamp.trim(), source, message)
}

fn visible_pages(total: usize, size: usize, requested: usize) -> (usize, std::ops::Range<usize>) {
    let pages = total.div_ceil(size);
    let current = requested.min(pages.saturating_sub(1));
    let first = current
        .saturating_sub(size / 2)
        .min(pages.saturating_sub(size));
    (current, first..(first + size).min(pages))
}

fn field(parent: &Element, tag: &str, text: &str) -> Result<Element, JsValue> {
    let node = parent
        .owner_document()
        .ok_or(JsValue::NULL)?
        .create_element(tag)?;
    node.set_text_content(Some(text));
    parent.append_child(&node)?;
    Ok(node)
}

impl Reader {
    fn row(&self, line: &str, index: usize) -> Result<Element, JsValue> {
        let el = self.doc.create_element("details")?;
        let summary = field(&el, "summary", "")?;
        let (stamp, source, message) = fields(line);
        let ordinal;
        let stamp = if stamp.is_empty() {
            ordinal = format!("#{}", index + 1);
            &ordinal
        } else {
            stamp
        };
        field(&summary, "span", stamp)?;
        field(&summary, "b", source)?;
        field(&summary, "span", message)?;
        field(&el, "pre", line)?;
        Ok(el)
    }

    pub(super) fn timeline(&self, text: &str) -> Result<(), JsValue> {
        let get = |id| element(&self.doc, id);
        let raw = !self.area.has_attribute("hidden");
        let count = text.lines().count();
        get("log-count")?.set_text_content(Some(&count.to_string()));
        get("log-empty")?
            .dyn_into::<HtmlElement>()?
            .set_hidden(count != 0);
        let size = self.page_size;
        let (page, pages) = visible_pages(count, size, self.page.get());
        self.page.set(page);
        let start = page * size;
        let end = (start + size).min(count);
        let range = (!raw && count > 0).then(|| format!("{}–{end} / {count}", start + 1));
        get("log-range")?.set_text_content(range.as_deref());
        let ticks = get("log-ticks")?;
        let list = get("log-list")?;
        if raw {
            return Ok(());
        }
        for (id, disabled) in [("log-prev", page == 0), ("log-next", end == count)] {
            let button = get(id)?;
            if disabled {
                button.set_attribute("disabled", "")?;
            } else {
                button.remove_attribute("disabled")?;
            }
        }
        // Unchanged records keep their disclosure and keyboard focus.
        let limit = pages.len() as u32;
        let samples = text.lines().step_by(size).skip(pages.start);
        for (index, (i, line)) in pages.zip(samples).enumerate() {
            let button = match ticks.children().item(index as u32) {
                Some(button) => button,
                None => field(&ticks, "button", "")?,
            };
            let at = i * size;
            let (time, _, _) = fields(line);
            // Several pages may start in the same microsecond during boot.
            button.set_text_content(Some(time));
            field(
                &button,
                "span",
                &format!("{}–{}", at + 1, (at + size).min(count)),
            )?;
            button.set_attribute("data-log-page", &i.to_string())?;
            button.set_attribute("aria-pressed", if i == page { "true" } else { "false" })?;
        }
        while let Some(extra) = ticks.children().item(limit) {
            extra.remove();
        }
        for (idx, line) in text.lines().skip(start).take(size).enumerate() {
            if let Some(old) = list.children().item(idx as u32) {
                if old
                    .last_element_child()
                    .and_then(|e| e.text_content())
                    .as_deref()
                    == Some(line)
                    && old.get_attribute("data-row").as_deref() == Some(&(start + idx).to_string())
                {
                    continue;
                }
                old.remove();
            }
            let row = self.row(line, start + idx)?;
            row.set_attribute("data-row", &(start + idx).to_string())?;
            list.insert_before(
                &row,
                list.children()
                    .item(idx as u32)
                    .as_ref()
                    .map(|e| e.as_ref()),
            )?;
        }
        while let Some(extra) = list.children().item((end - start) as u32) {
            extra.remove();
        }
        Ok(())
    }

    fn navigate(&self, el: &Element) -> Result<(), JsValue> {
        let id = el.id();
        let mut next = self.page.get();
        let raw = match id.as_str() {
            "log-events" => false,
            "log-raw" => true,
            "log-prev" => {
                next = next.saturating_sub(1);
                false
            }
            "log-next" => {
                next += 1;
                false
            }
            "scrollDownButton" => {
                next = usize::MAX;
                !self.area.has_attribute("hidden")
            }
            "scrollUpButton" => {
                next = 0;
                !self.area.has_attribute("hidden")
            }
            _ => {
                let Some(i) = el
                    .get_attribute("data-log-page")
                    .and_then(|s| s.parse().ok())
                else {
                    return Ok(());
                };
                next = i;
                false
            }
        };
        self.page.set(next);
        let get = |id| element(&self.doc, id);
        for (key, active) in [("log-events", !raw), ("log-raw", raw)] {
            get(key)?.set_attribute("aria-pressed", if active { "true" } else { "false" })?;
        }
        self.area
            .dyn_ref::<HtmlElement>()
            .ok_or(JsValue::NULL)?
            .set_hidden(!raw);
        self.timeline(&self.value("syslog"))?;
        match id.as_str() {
            "scrollDownButton" => get("scrollUpButton")?.scroll_into_view_with_bool(false),
            "scrollUpButton" | "log-next" | "log-prev" => {
                get("scrollDownButton")?.scroll_into_view()
            }
            _ => (),
        }
        Ok(())
    }
}

pub(super) fn attach(reader: &Rc<Reader>) -> Result<(), JsValue> {
    crate::navigation::merge_tabs(&reader.doc)?;
    if reader
        .doc
        .document_element()
        .is_some_and(|el| el.client_width() < 768)
    {
        element(&reader.doc, "log-filters")?.remove_attribute("open")?;
    }
    let state = reader.clone();
    listen(&reader.root, "click", move |event| {
        if let Some(el) = event.target().and_then(|n| n.dyn_into::<Element>().ok())
            && let Ok(Some(button)) = el.closest("button")
        {
            let _ = state.navigate(&button);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_known_prefixes_are_split() {
        assert_eq!(
            fields("[15:01 UTC] daemon.err: a: b"),
            ("15:01 UTC", "daemon.err", "a: b")
        );
        assert_eq!(fields("[  0.003] x: <tag>"), ("0.003", "", "x: <tag>"));
        assert_eq!(fields("plain: notice"), ("", "", "plain: notice"));
        assert_eq!(fields("[abc] x.unknown: y"), ("abc", "", "x.unknown: y"));
    }
    #[test]
    fn index_and_rows_track_the_viewport_and_clamp_to_the_new_result() {
        for size in [1, 9, 20, 43] {
            for total in [0, 1, 20, 21, 1000, 100_000] {
                for requested in [0, 1, 10, 200, usize::MAX] {
                    let (current, range) = visible_pages(total, size, requested);
                    assert!(range.len() <= size);
                    assert!(total == 0 || (range.contains(&current) && current * size < total));
                    assert!(range.end <= total.div_ceil(size));
                }
            }
        }
    }
}
