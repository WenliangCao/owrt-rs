//! Project a single iptables table. Family and table are fixed by the
//! pending request; a reference cannot jump to another table.
use super::super::format::{Labels, scaled};
use super::parse::{Header, Row, dump};
use crate::html::escape;
use std::{collections::BTreeMap, fmt::Write as _};

pub(super) const RAW: &str = "font-family:monospace;font-size:smaller;text-align:right";

pub(super) fn counter(value: u64, raw: bool, bytes: bool) -> String {
    if raw {
        return value.to_string();
    }
    let mut s = scaled(value as f64, 2);
    if bytes {
        s.push('B')
    }
    s
}

const HEADERS: [&str; 10] = [
    "packets-short",
    "traffic",
    "target",
    "protocol",
    "in",
    "out",
    "source",
    "destination",
    "options",
    "comment",
];

fn number(value: u64, raw: bool, bytes: bool) -> String {
    let style = if raw {
        format!(r#" style="{RAW}""#)
    } else {
        String::new()
    };
    let unit = if bytes { "B" } else { "" };
    format!(
        r#"<div class="nowrap"{style} data-format="%.2m{unit}" data-value="{value}">{}</div>"#,
        counter(value, raw, bytes)
    )
}

fn device(name: &str) -> String {
    if name == "*" {
        "*".into()
    } else {
        format!(r#"<span class="ifacebadge nowrap">{}</span>"#, escape(name))
    }
}

fn rule(out: &mut String, cols: &[String; 10], r: &Row<'_>, index: usize, jump: bool, raw: bool) {
    let target = if r.target.is_empty() {
        "-".into()
    } else {
        format!(
            r#"<span class="target{}">{}</span>"#,
            if jump { " jump" } else { "" },
            escape(r.target)
        )
    };
    let _ = write!(out, r#"<tr class="tr cbi-rowstyle-{}">"#, index % 2 + 1);
    for (name, value) in cols.iter().zip([
        number(r.packets, raw, false),
        number(r.bytes, raw, true),
        target,
        escape(r.protocol),
        device(r.input),
        device(r.output),
        escape(r.source),
        escape(r.destination),
        escape(&r.options),
    ]) {
        let _ = write!(out, r#"<td class="td" data-title="{name}">{value}</td>"#);
    }
    let comment = escape(r.comment);
    let _ = write!(
        out,
        r#"<td class="td" data-title="{}" data-value="{comment}">{comment}</td></tr>"#,
        cols[9]
    );
}

pub(super) fn render(
    labels: &Labels,
    id: &str,
    title: &str,
    body: &str,
    raw: bool,
    hide: bool,
) -> String {
    let chains = dump(body);
    let mut refs: BTreeMap<_, Vec<_>> = chains.iter().map(|c| (c.name, Vec::new())).collect();
    for c in &chains {
        for row in &c.rules {
            if let Some(list) = refs.get_mut(row.target) {
                list.push((c.name, row.line));
            }
        }
    }
    let cols = HEADERS.map(|id| labels.text(id));
    let mut html = String::new();
    if chains.is_empty() {
        return html;
    }
    let _ = write!(html, "<h3>{}: {title}</h3><div>", labels.text("table"));
    for c in chains {
        let label = labels.text("chain");
        let name = escape(c.name);
        let tag = format!("rule_{}_{name}", id.to_ascii_lowercase());
        let empty = c.rules.is_empty();
        let hidden = if empty && hide {
            r#" style="display:none""#
        } else {
            ""
        };
        let _ = write!(
            html,
            r#"<div data-chain="{name}" data-empty="{empty}"{hidden}><h4 id="{tag}">{label} <em>{name}</em> "#
        );
        match c.header {
            Header::Policy {
                verdict,
                packets,
                bytes,
            } => {
                let _ = write!(
                    html,
                    "<span>({}: <em>{}</em>, {packets} {}, {} {})</span>",
                    labels.text("policy"),
                    escape(verdict),
                    labels.text("packets"),
                    counter(bytes, false, true),
                    labels.text("traffic")
                );
            }
            Header::References(n) => {
                // A malformed dump may repeat a chain. Never multiply the
                // entire list of callers by the number of duplicates.
                let list = refs.get_mut(c.name).map(std::mem::take).unwrap_or_default();
                let class = if list.is_empty() {
                    ""
                } else {
                    " cbi-tooltip-container"
                };
                let _ = write!(
                    html,
                    r#"<span class="references{class}">({n} {})"#,
                    labels.text("references")
                );
                if !list.is_empty() {
                    html.push_str(
                        r#"<small class="cbi-tooltip ifacebadge" style="top:1em; left:auto"><ul>"#,
                    );
                    for (from, line) in list {
                        let _ = write!(
                            html,
                            r#"<li>{label}<!----> <span class="jump" data-num="{line}">{}</span>, {} #{line}</li>"#,
                            escape(from),
                            labels.text("rule")
                        );
                    }
                    html.push_str("</ul></small>");
                }
                html.push_str("</span>");
            }
        }
        let _ = write!(
            html,
            r#"</h4><table class="table" data-sort-key="table_{tag}"><tr class="tr table-titles">"#
        );
        for col in &cols {
            let _ = write!(
                html,
                r#"<th class="th" data-sortable-row="true">{col}</th>"#
            );
        }
        html.push_str("</tr>");
        if empty {
            let _ = write!(
                html,
                r#"<tr class="tr placeholder"><td class="td">{}</td></tr>"#,
                labels.text("empty")
            );
        }
        for (idx, r) in c.rules.iter().enumerate() {
            rule(&mut html, &cols, r, idx, refs.contains_key(r.target), raw);
        }
        html.push_str("</table></div>");
    }
    html.push_str("</div>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn references_and_markup_only_live_within_the_dump() {
        let labels = Labels(BTreeMap::default());
        let dump = "Chain IN (policy ACCEPT 1 packets, 2000 bytes)\n1 2 12345 test tcp -- * * ::/0 ::/0 /* <label> */\n";
        let html = render(&labels, "ipv6-Filter", "Filter", dump, false, false);
        assert!(html.contains("&lt;label&gt;") && !html.contains("<label>"));
        assert!(!html.contains("target jump"));
        let html = render(
            &labels,
            "ipv6-Filter",
            "Filter",
            &format!("{dump}Chain test (1 references)\n"),
            true,
            true,
        );
        assert!(html.contains("target jump") && html.contains(r#"data-num="1">IN"#));
        assert!(html.contains("display:none") && html.contains(">12345</div>"));
        let repeated = render(
            &labels,
            "ipv6-Filter",
            "Filter",
            &format!("{dump}{}", "Chain test (1 references)\n".repeat(256)),
            true,
            true,
        );
        assert_eq!(repeated.matches(r#"data-num="1""#).count(), 1);
    }
}
