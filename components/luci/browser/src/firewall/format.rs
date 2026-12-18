//! Only the vocabulary used by the shipped LMO templates can introduce
//! elements. Interpolate an argument once, never parse it as a template.
use crate::html::escape;
use std::collections::BTreeMap;

pub(super) struct Labels(pub(super) BTreeMap<String, String>);

impl Labels {
    pub(super) fn text(&self, id: &str) -> String {
        escape(self.0.get(id).map_or(id, String::as_str))
    }

    pub(super) fn get(&self, id: &str) -> Option<String> {
        self.0.get(id).map(|v| escape(v))
    }

    pub(super) fn format(&self, id: &str, values: &[&str]) -> String {
        self.0
            .get(id)
            .map_or_else(|| escape(id), |template| expand(template, values))
    }
}

// Text slots contain escaped text or code-generated fragments. The one
// link slot can only produce a same-page fragment, never a navigable URL.
fn expand(mut template: &str, values: &[&str]) -> String {
    let mut out = String::new();
    let mut args = values.iter().copied();
    const TAGS: [&str; 8] = [
        "<var>",
        "</var>",
        "<strong>",
        "</strong>",
        "<em>",
        "</em>",
        "</a>",
        "<br />",
    ];
    const SLOTS: [&str; 6] = ["%s", "%h", "%d", "%q", "%.1000m", "%.1024m"];
    while !template.is_empty() {
        if let Some(tag) = TAGS.iter().copied().find(|t| template.starts_with(t)) {
            out.push_str(tag);
            template = &template[tag.len()..];
        } else if let Some(next) = template.strip_prefix(r##"<a href="#%q.%q">"##) {
            out.push_str(r##"<a href="#"##);
            for i in 0..2 {
                if i != 0 {
                    out.push('.')
                }
                // Quoted attribute context: even a misplaced catalogue
                // link around a tag argument cannot terminate this value.
                let part = args.next().unwrap_or_default();
                if part.contains(['"', '<', '>']) {
                    out.push_str(&escape(part))
                } else {
                    out.push_str(part)
                }
            }
            out.push_str(r#"">"#);
            template = next;
        } else if let Some(slot) = SLOTS.iter().copied().find(|t| template.starts_with(t)) {
            out.push_str(args.next().unwrap_or_default());
            template = &template[slot.len()..];
        } else {
            let len = template
                .char_indices()
                .skip(1)
                .find(|(_, c)| matches!(c, '<' | '%'))
                .map_or(template.len(), |(i, _)| i);
            out.push_str(&escape(&template[..len]));
            template = &template[len..];
        }
    }
    out
}

// LuCI's %.1024m and %.1000m specify *precision*, not field width.
// Both divide by 1000 and render one decimal after crossing the unit.
pub(super) fn quantity(value: f64) -> String {
    scaled(value, 1)
}
pub(super) fn scaled(mut value: f64, precision: usize) -> String {
    let mut unit = "";
    for suffix in ["K", "M", "G", "T", "P", "E"] {
        if value <= 1000.0 {
            break;
        }
        value /= 1000.0;
        unit = suffix;
    }
    if unit.is_empty() {
        return format!("{value} ");
    }
    // toFixed rounds positive halfway cases up. Rust formatting uses
    // ties-to-even. Only these binary fractions lie exactly halfway
    // between the relevant decimals, with an even lower digit.
    if match precision {
        1 => value.fract() == 0.25,
        2 => matches!(value.fract(), 0.125 | 0.625),
        _ => false,
    } {
        value = value.next_up()
    }
    format!("{value:.precision$} {unit}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counter_precision_uses_the_shipped_decimal_formatter() {
        for (n, expected) in [
            (0, "0 "),
            (1000, "1000 "),
            (1024, "1.0 K"),
            (1250, "1.3 K"),
            (1536, "1.5 K"),
            (1_000_000, "1000.0 K"),
            (1_048_576, "1.0 M"),
        ] {
            assert_eq!(quantity(f64::from(n)), expected);
        }
    }

    #[test]
    fn translated_tags_and_arguments_are_different_trust_boundaries() {
        let injected = escape("<img src=x>%h");
        assert_eq!(
            expand("<var>%s</var> is <strong>%s</strong>", &["host", &injected]),
            "<var>host</var> is <strong>&lt;img src=x&gt;%h</strong>"
        );
        let html = expand(r##"<a href="#%q.%q">%h</a>"##, &["fw4", "input", "input"]);
        assert_eq!(html, r##"<a href="#fw4.input">input</a>"##);
        let bad = expand(
            r##"<a href="#%q.%q"><img onload=x></a>"##,
            &["a", r#"x" foo="y"#],
        );
        assert!(!bad.contains("<img") && !bad.contains("foo=\""));
        assert_eq!(
            expand("流量 %.1000mPackets / %.1024mBytes", &["1 ", "2 Ki"]),
            "流量 1 Packets / 2 KiBytes"
        );
    }
}
