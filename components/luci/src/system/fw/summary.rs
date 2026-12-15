//! Installed firewall catalogues translate whole conditional sentences.
//! Expand their three bounded data constructs (insert, choose, repeat),
//! never a script. Only the text and tooltip markup used by LuCI may pass.
use super::super::check::fw::{limit, positive, protocol, word};
use super::{Json, Page, text};
use crate::{overview::zone_style, page::escape};
use std::fmt::Write as _;

pub(super) enum Value {
    Text(String),
    Flag(bool),
    Items(Vec<Value>),
    Fields(Vec<(&'static str, Value)>),
}
use Value::*;

impl Value {
    fn lookup(&self, name: &str) -> Option<&Self> {
        if let Fields(fields) = self {
            fields.iter().find(|f| f.0 == name).map(|(_, v)| v)
        } else {
            None
        }
    }

    fn set(&self) -> bool {
        match self {
            Text(s) => !s.is_empty(),
            Flag(b) => *b,
            Items(v) => !v.is_empty(),
            Fields(v) => !v.is_empty(),
        }
    }
}

// Scan one level. Delimiters in a nested substitution belong to that
// substitution and a value inserted later is never scanned as a template.
fn split<'a>(s: &'a str, delimiters: &str) -> Option<(&'a str, char, &'a str)> {
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            c if depth == 0 && delimiters.contains(c) => return Some((&s[..i], c, &s[i + 1..])),
            _ => (),
        }
    }
    None
}

fn expand(
    mut s: &str,
    fields: &Value,
    item: Option<&Value>,
    next: bool,
    depth: u8,
    out: &mut String,
) -> Option<()> {
    let depth = depth.checked_sub(1)?;
    while let Some((head, tail)) = s.split_once("%{") {
        if out.len() > 65536 {
            return None;
        }
        out.push_str(head);
        let (body, _, rest) = split(tail, "}")?;
        s = rest;
        let (key, op, args) = split(body, "?#").unwrap_or((body, ' ', ""));
        let mut path = key.split('.');
        let flag = Flag(next);
        let first = match path.next()? {
            "item" => item,
            "next" => Some(&flag),
            name => fields.lookup(name),
        };
        let value = first.and_then(|v| path.try_fold(v, Value::lookup));
        match op {
            '?' => {
                let (yes, _, no) = split(args, ":").unwrap_or((args, ':', ""));
                let branch = if value.is_some_and(Value::set) {
                    yes
                } else {
                    no
                };
                expand(branch, fields, item, next, depth, out)?;
            }
            '#' => {
                if let Some(Items(values)) = value {
                    for (i, v) in values.iter().enumerate() {
                        expand(args, fields, Some(v), i > 0, depth, out)?;
                    }
                }
            }
            _ => {
                if let Some(Text(t)) = value {
                    out.push_str(&escape(t));
                }
            }
        }
    }
    out.push_str(s);
    (out.len() <= 65536).then_some(())
}

fn markup(template: &str, fields: &Value) -> String {
    let mut out = String::new();
    if expand(template, fields, None, false, 12, &mut out).is_none() {
        return escape(template);
    }
    let mut rest = out.as_str();
    while let Some((_, tail)) = rest.split_once('<') {
        let Some((tag, after)) = tail.split_once('>') else {
            return escape(&out);
        };
        if !matches!(
            tag,
            "var"
                | "/var"
                | "span"
                | "/span"
                | r#"var class="cbi-tooltip-container""#
                | r#"span class="cbi-tooltip""#
        ) && !tag
            .strip_prefix("var data-tooltip=\"")
            .and_then(|v| v.strip_suffix('"'))
            .is_some_and(|v| !v.contains(['"', '<']))
        {
            return escape(&out);
        }
        rest = after;
    }
    out
}

pub(super) fn values<'a>(row: &'a Json, key: &str) -> Vec<&'a str> {
    match row.get(key) {
        Some(Json::Array(v)) => v.iter().filter_map(Json::as_str).collect(),
        Some(Json::Str(s)) => s.split_whitespace().collect(),
        _ => Vec::new(),
    }
}

fn inverted(row: &Json, key: &str) -> Value {
    Items(
        values(row, key)
            .into_iter()
            .map(|s| {
                let raw = if key.ends_with("_ip") {
                    s.to_ascii_lowercase()
                } else {
                    s.to_owned()
                };
                let value = positive(&raw);
                Fields(vec![
                    ("inv", Flag(value != raw)),
                    ("val", Text(value.to_owned())),
                    ("ival", Text(raw)),
                ])
            })
            .collect(),
    )
}

pub(super) fn badge(p: &Page, zone: &str, empty: &str) -> String {
    let inner = if zone.is_empty() || zone == "*" {
        format!("<em>{}</em>", p.t(empty))
    } else {
        format!("<strong>{}</strong>", escape(zone))
    };
    format!(
        r#"<span class="zonebadge" style="{}">{inner}</span>"#,
        zone_style(zone)
    )
}

fn mark(raw: &str) -> Option<Value> {
    let s = positive(raw);
    let (n, mask) = s.split_once('/').map_or((s, None), |(x, y)| (x, Some(y)));
    let mut parts = vec![
        ("inv", Flag(raw != s)),
        ("num", Text(format!("0x{:02X}", word(n)?))),
        ("val", Text(raw.to_ascii_uppercase().replace('X', "x"))),
    ];
    if let Some(mask) = mask {
        parts.push(("mask", Text(format!("0x{:02X}", word(mask)?))));
    }
    Some(Fields(parts))
}

const PROTO: &str = r#"Forwarded %{ipv6?%{ipv4?<var>IPv4</var> and <var>IPv6</var>:<var>IPv6</var>}:<var>IPv4</var>}%{proto?, protocol %{proto#%{next?, }<var>%{item.name}</var>}}%{mark?, mark <var%{mark.inv? data-tooltip="Match fwmarks except %{mark.num}%{mark.mask? with mask %{mark.mask}}.":%{mark.mask? data-tooltip="Mask fwmark value with %{mark.mask} before compare."}}>%{mark.val}</var>}"#;
const FROM: &str = r#"From %{src}%{src_device?, interface <var>%{src_device}</var>}%{src_ip?, IP %{src_ip#%{next?, }<var%{item.inv? data-tooltip="Match IP addresses except %{item.val}."}>%{item.ival}</var>}}%{src_port?, port %{src_port#%{next?, }<var%{item.inv? data-tooltip="Match ports except %{item.val}."}>%{item.ival}</var>}}"#;
const TO: &str = r#"To %{dest}%{dest_device?, via interface <var>%{dest_device}</var>}%{dest_ip?, IP %{dest_ip#%{next?, }<var%{item.inv? data-tooltip="Match IP addresses except %{item.val}."}>%{item.ival}</var>}}%{dest_port?, port %{dest_port#%{next?, }<var%{item.inv? data-tooltip="Match ports except %{item.val}."}>%{item.ival}</var>}}"#;
const RATE: &str = r#"Limit matching to <var>%{limit.num}</var> packets per <var>%{limit.unit}</var>%{limit.burst? burst <var>%{limit.burst}</var>}"#;

pub(super) fn nat_match(p: &Page, row: &Json) -> String {
    let val = |name| text(row, name).unwrap_or_default();
    let default6 = ["src_ip", "dest_ip", "snat_ip"]
        .iter()
        .any(|key| val(key).contains(':'));
    let (ipv4, ipv6) = match val("family").to_ascii_lowercase().as_str() {
        "all" | "*" | "any" => (true, true),
        "ipv6" => (false, true),
        "" => (!default6, default6),
        _ => (true, false),
    };
    let protos = values(row, "proto")
        .into_iter()
        .filter(|v| !matches!(*v, "any" | "*" | "all"))
        .map(|v| {
            let label = protocol(v).map_or(v, |(_, title)| title);
            Fields(vec![("name", Text(label.to_owned()))])
        })
        .collect();
    let mut attrs = vec![
        ("ipv4", Flag(ipv4)),
        ("ipv6", Flag(ipv6)),
        ("proto", Items(protos)),
        ("src_ip", inverted(row, "src_ip")),
        ("dest_ip", inverted(row, "dest_ip")),
        ("src_port", inverted(row, "src_port")),
        ("dest_port", inverted(row, "dest_port")),
        ("dest_device", Text(val("device").into())),
    ];
    if let Some(m) = mark(val("mark")) {
        attrs.push(("mark", m));
    }
    let rate = limit(val("limit"));
    if let Some((n, unit)) = rate {
        attrs.push((
            "limit",
            Fields(vec![
                ("num", Text(n.to_string())),
                ("unit", Text(p.lang.tr(unit).to_owned())),
                ("burst", Text(val("limit_burst").to_owned())),
            ]),
        ));
    }
    let fields = Fields(attrs);
    let mut out = format!(
        "<small><span>{}</span><br>",
        markup(p.lang.tr(PROTO), &fields)
    );
    for (msg, key, zone) in [(FROM, "%{src}", "*"), (TO, "%{dest}", val("src"))] {
        let template = p.lang.tr(msg);
        let (before, after) = template.split_once(key).unwrap_or((template, ""));
        let label = if zone.is_empty() {
            "this device"
        } else {
            "any zone"
        };
        let _ = write!(
            out,
            "<span>{}{}{}</span><br>",
            markup(before, &fields),
            badge(p, zone, label),
            markup(after, &fields)
        );
    }
    if rate.is_some() {
        let _ = write!(out, "<span>{}</span>", markup(p.lang.tr(RATE), &fields));
    }
    out.push_str("</small>");
    out
}

pub(super) fn nat_action(p: &Page, row: &Json) -> String {
    let msg = match text(row, "target").unwrap_or_default() {
        "SNAT" => {
            r#"<var data-tooltip="SNAT">Statically rewrite</var> to source %{snat_ip?IP <var>%{snat_ip}</var>} %{snat_port?port <var>%{snat_port}</var>}"#
        }
        "MASQUERADE" => r#"<var data-tooltip="MASQUERADE">Automatically rewrite</var> source IP"#,
        "ACCEPT" => r#"<var data-tooltip="ACCEPT">Prevent source rewrite</var>"#,
        other => return escape(other),
    };
    let fields = Fields(
        ["snat_ip", "snat_port"]
            .into_iter()
            .map(|k| (k, Text(text(row, k).unwrap_or_default().into())))
            .collect(),
    );
    format!("<span>{}</span>", markup(p.lang.tr(msg), &fields))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn templates_do_not_reparse_values_or_allow_arbitrary_tags() {
        let data = Fields(vec![(
            "v",
            Items(vec![Text("a".into()), Text("b&%{v}".into())]),
        )]);
        assert_eq!(
            markup("%{v?%{v#%{next?, }<var>%{item}</var>}:no}", &data),
            "<var>a</var>, <var>b&amp;%{v}</var>"
        );
        assert!(!markup("<b>test</b>", &data).contains('<'));
        assert!(!markup(r#"<var data-tooltip="one" class="two">x</var>"#, &data).contains('<'));
        assert_eq!(markup("%{bad?x:ok}", &data), "ok");
    }
}
