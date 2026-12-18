use super::*;
use crate::{amount::bytes, sort};
use std::fmt::Write as _;

pub(super) const PAGE: usize = 100;
fn summary<'a>(data: &'a Database, pkg: &'a Package) -> (&'a str, bool) {
    let raw = if pkg.description.is_empty() {
        data.available.get(&pkg.name).unwrap_or(pkg)
    } else {
        pkg
    };
    let (text, more) = raw
        .description
        .split_once('\n')
        .map_or((&*raw.description, false), |(t, _)| (t, true));
    (text.trim(), more)
}
fn description(data: &Database, pkg: &Package) -> String {
    let (line, more) = summary(data, pkg);
    let mut text = line.to_owned();
    if more {
        text.push('…');
    }
    text
}

// Literal matches only. Never run a package name or query as a pattern
// or insert translated markup inside a match.
fn highlight(text: &str, needle: &str) -> String {
    // The original tests the unescaped text, then marks the escaped
    // representation. Don't create a mark across an HTML entity.
    if needle.is_empty() || needle.contains(['<', '>', '&', '"', '\'']) {
        return escape(text);
    }
    let mut out = String::new();
    let mut rest = text;
    let mut pending = 0;
    while let Some(c) = rest[pending..].chars().next() {
        let step = c.len_utf8();
        let same = rest[pending..].get(..needle.len()).is_some_and(|s| {
            s.eq_ignore_ascii_case(needle) || (!s.is_ascii() && s.to_lowercase() == needle)
        });
        if same {
            out.push_str(&escape(&rest[..pending]));
            let end = pending + needle.len();
            let _ = write!(out, "<ins>{}</ins>", escape(&rest[pending..end]));
            rest = &rest[end..];
            pending = 0;
        } else {
            pending += step;
        }
    }
    out.push_str(&escape(rest));
    out
}

pub(super) fn version(raw: &str) -> String {
    if raw.is_empty() {
        return "-".into();
    }
    let mut start = 0;
    let separator = |c: char| !(c.is_ascii_alphanumeric() || c == '_');
    for word in raw.split_inclusive(separator) {
        let token = word.trim_end_matches(separator);
        if (32..=40).contains(&token.len())
            && token
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            let ix = start;
            return format!(
                r#"{0}<span data-tooltip="{token}">{1}…</span>{2}"#,
                escape(&raw[..ix]),
                &token[..8],
                escape(&raw[ix + token.len()..])
            );
        }
        start += word.len();
    }
    escape(raw)
}

impl App {
    pub(super) fn space(&self, mount: &Value) -> Result {
        let (size, free) = mount.pair().ok_or(JsValue::NULL)?;
        let (size, free) = (size.number() as i64, free.number() as i64);
        let used = size.saturating_sub(free);
        let pct = if size > 0 {
            (100. / size as f64 * used as f64).floor() as i64
        } else {
            100
        };
        let bar = child(&self.view, ".cbi-progressbar")?;
        child(&bar, "div")?.set_attribute("style", &format!("width:{pct}%"))?;
        bar.set_attribute(
            "title",
            &format_label(
                &self.label("disk"),
                &[&format!("{pct}%"), &bytes(used), &bytes(size), &bytes(free)],
            ),
        )
    }
    pub(super) fn status(&self, html: &str) -> Result {
        child(&self.view, "#packages tbody")?.set_inner_html(&format!(
            r#"<tr class="tr placeholder"><td class="td col-2 left">{html}</td></tr>"#
        ));
        Ok(())
    }
    pub(super) fn filter(&self) -> Result {
        let filter =
            match attr(&child(&self.view, "[name=filter_i18n]:checked")?, "value")?.as_str() {
                "none" => Filter::None,
                "all" => Filter::All,
                _ => Filter::Language,
            };
        let pattern = self.input("filter")?.value().to_lowercase();
        let data = self.data.borrow();
        let tab = self.tab.get();
        let index = data.index(tab);
        let mut rows = self.rows.borrow_mut();
        rows.clear();
        for (i, pkg) in index.named() {
            let Some(action) = data.action(tab, pkg) else {
                continue;
            };
            if !data.visible(&pkg.name, filter) {
                continue;
            }
            if !pattern.is_empty()
                && !pkg.name.to_lowercase().contains(&pattern)
                && !description(&data, pkg).to_lowercase().contains(&pattern)
            {
                continue;
            }
            rows.push((i, action));
        }
        if !pattern.is_empty() {
            // Filtering sorts the marked-up names, not the raw strings.
            rows.sort_by_cached_key(|(i, _)| highlight(&index.at(*i).name, &pattern));
        }
        drop(rows);
        *self.pattern.borrow_mut() = pattern;
        self.page(0)
    }
    pub(super) fn page(&self, start: usize) -> Result {
        let rows = self.rows.borrow();
        if start > 0 && start >= rows.len() {
            return Ok(());
        }
        self.offset.set(start);
        let end = (start + PAGE).min(rows.len());
        let label = if rows.is_empty() {
            self.label("noPackages")
        } else {
            format_label(
                &self.label("display"),
                &[
                    &(start + 1).to_string(),
                    &end.to_string(),
                    &rows.len().to_string(),
                ],
            )
        };
        let pagers = self.view.query_selector_all(".controls > .pager")?;
        for i in 0..pagers.length() {
            let el = pagers.get(i).ok_or(JsValue::NULL)?.dyn_into::<Element>()?;
            el.parent_element()
                .ok_or(JsValue::NULL)?
                .remove_attribute("style")?;
            el.set_attribute("data-offset", &start.to_string())?;
            child(&el, ".text")?.set_text_content(Some(&label));
            for (selector, off) in [(".prev", start == 0), (".next", end == rows.len())] {
                child(&el, selector)?.toggle_attribute_with_force("disabled", off)?;
            }
        }
        if rows.is_empty() {
            let text = self.input("filter")?.value();
            let placeholder = if text.is_empty() {
                self.t("none")
            } else {
                format!(
                    r##"<span>{}</span> (<a href="#" data-ui="clear">{}</a>)"##,
                    self.rich("noMatch", &[&escape(&text)]),
                    self.t("reset")
                )
            };
            return self.status(&placeholder);
        }
        let data = self.data.borrow();
        let tab = self.tab.get();
        let index = data.index(tab);
        let pattern = self.pattern.borrow();
        let mut out = String::new();
        let headers = self.view.query_selector_all("#packages th")?;
        let title = |i| {
            escape(
                &headers
                    .get(i)
                    .and_then(|th| th.text_content())
                    .unwrap_or_default(),
            )
        };
        let (name, ver, size, desc) = (title(0), title(1), title(2), title(3));
        for (row, &(i, action)) in rows[start..end].iter().enumerate() {
            let stripe = 1 + row % 2;
            let pkg = index.at(i);
            let raw = escape(&pkg.name);
            let avail = data.available.get(&pkg.name);
            let mut v = version(&pkg.version);
            if tab == Tab::Updates
                && let Some(next) = avail
            {
                let _ = write!(v, " » {}", version(&next.version));
            }
            let n = if pkg.download > 0 {
                pkg.download
            } else {
                avail.map_or(0, |p| p.download)
            };
            let display = if n == 0 {
                "-".to_owned()
            } else if pkg.download > 0 {
                bytes(n)
            } else {
                format!("~{}", bytes(n))
            };
            let text = description(&data, pkg);
            let details = highlight(if text.is_empty() { "-" } else { &text }, &pattern);
            let key = highlight(&pkg.name, &pattern);
            let _ = write!(
                out,
                r#"<tr class="tr cbi-rowstyle-{stripe}"><td class="td col-2 left" data-title="{name}">{key}</td><td class="td col-2 left version" data-title="{ver}">{v}</td><td class="td col-1 center size" data-title="{size}" data-value="{n}">{display}</td><td class="td col-10 left" data-title="{desc}">{details}</td><td class="td right cbi-section-actions">"#
            );
            let (color, label, extra) = match action {
                Action::Present => ("neutral", "present", r#" disabled="disabled""#.to_owned()),
                Action::Remove => (
                    "negative",
                    "remove",
                    format!(r#" data-package="{raw}" data-ui="remove""#),
                ),
                Action::Install | Action::Upgrade => {
                    let (key, color) = if action == Action::Install {
                        ("install", "action")
                    } else {
                        ("upgrade", "positive")
                    };
                    (
                        color,
                        key,
                        format!(r#" data-package="{raw}" data-action="{key}" data-ui="detail""#),
                    )
                }
            };
            let _ = write!(
                out,
                r#"<div class="btn cbi-button-{color}"{extra}>{}</div></td></tr>"#,
                self.t(label)
            );
        }
        let table = child(&self.view, "#packages tbody")?;
        table.set_inner_html(&out);
        sort::restore(&self.view)
    }
    pub(super) fn mode(&self, node: &Element) -> Result {
        let tab = match attr(node, "data-mode")?.as_str() {
            "installed" => Tab::Installed,
            "updates" => Tab::Updates,
            _ => Tab::Available,
        };
        if self.tab.replace(tab) == tab {
            return Ok(());
        }
        let old = child(&self.view, ".mode .cbi-tab")?;
        for (row, add, remove) in [
            (&old, "cbi-tab-disabled", "cbi-tab"),
            (node, "cbi-tab", "cbi-tab-disabled"),
        ] {
            row.class_list().remove_1(remove)?;
            row.class_list().add_1(add)?;
        }
        self.filter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hints_and_literal_marks_do_not_parse_package_markup() {
        assert_eq!(
            highlight("<name>+A+a", "a"),
            "&lt;n<ins>a</ins>me&gt;+<ins>A</ins>+<ins>a</ins>"
        );
        assert_eq!(
            highlight("Ü 中文 <..>", "中文"),
            "Ü <ins>中文</ins> &lt;..&gt;"
        );
        assert_eq!(highlight("<tag>", "<tag>"), "&lt;tag&gt;");
        assert_eq!(highlight("a.b..c", ".."), "a.b<ins>..</ins>c");
        assert_eq!(
            version("前缀-abcdef0123456789abcdef0123456789-r1"),
            "前缀-<span data-tooltip=\"abcdef0123456789abcdef0123456789\">abcdef01…</span>-r1"
        );
    }
}
