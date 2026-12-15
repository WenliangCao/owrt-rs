//! Installed firewall catalogues translate whole conditional sentences.
//! Expand their three bounded data constructs (insert, choose, repeat),
//! never a script. Only the text and tooltip markup used by LuCI may pass.
use super::super::check::fw::{dscp, limit, positive, protocol, word};
use super::{Json, Page, policy::Kind, text};
use crate::{
    overview::{zone_background, zone_style},
    page::escape,
};
use std::fmt::Write as _;

enum Value {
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
                let present = value.is_some_and(Value::set);
                // The short form %{key?:fallback} prints key on success.
                // Insert its escaped value, never evaluate it as a new template.
                if present
                    && yes.is_empty()
                    && let Some(Text(t)) = value
                {
                    out.push_str(&escape(t));
                } else {
                    expand(
                        if present { yes } else { no },
                        fields,
                        item,
                        next,
                        depth,
                        out,
                    )?;
                }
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
                let raw = if matches!(key, "src_ip" | "dest_ip" | "src_dip") {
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

fn badge(p: &Page, zone: &str, empty: &str, spot: Spot) -> String {
    let inner = if zone.is_empty() || zone == "*" {
        format!("<em>{}</em>", p.t(empty))
    } else {
        format!("<strong>{}</strong>", escape(zone))
    };
    let style = if matches!(spot, Spot::Forward) {
        zone_background(zone)
    } else {
        zone_style(zone)
    };
    format!(r#"<span class="zonebadge" style="{style}">{inner}</span>"#)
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

const RULE: &str = r#"%{src?%{dest?Forwarded:Incoming}:Outgoing} %{ipv6?%{ipv4?<var>IPv4</var> and <var>IPv6</var>:<var>IPv6</var>}:<var>IPv4</var>}%{proto?, protocol %{proto#%{next?, }%{item.types?<var class="cbi-tooltip-container">%{item.name}<span class="cbi-tooltip">ICMP with types %{item.types#%{next?, }<var>%{item}</var>}</span></var>:<var>%{item.name}</var>}}}%{mark?, mark <var%{mark.inv? data-tooltip="Match fwmarks except %{mark.num}%{mark.mask? with mask %{mark.mask}}.":%{mark.mask? data-tooltip="Mask fwmark value with %{mark.mask} before compare."}}>%{mark.val}</var>}%{dscp?, DSCP %{dscp.inv?<var data-tooltip="Match DSCP classifications except %{dscp.num?:%{dscp.name}}">%{dscp.val}</var>:<var>%{dscp.val}</var>}}%{helper?, helper %{helper.inv?<var data-tooltip="Match any helper except &quot;%{helper.name}&quot;">%{helper.val}</var>:<var data-tooltip="%{helper.name}">%{helper.val}</var>}}"#;
const RULE_FROM: &str = r#"From %{src}%{src_device?, interface <var>%{src_device}</var>}%{src_ip?, IP %{src_ip#%{next?, }<var%{item.inv? data-tooltip="Match IP addresses except %{item.val}."}>%{item.ival}</var>}}%{src_port?, port %{src_port#%{next?, }<var%{item.inv? data-tooltip="Match ports except %{item.val}."}>%{item.ival}</var>}}%{src_mac?, MAC %{src_mac#%{next?, }<var%{item.inv? data-tooltip="Match MACs except %{item.val}%{item.hint.name? a.k.a. %{item.hint.name}}.":%{item.hint.name? data-tooltip="%{item.hint.name}"}}>%{item.ival}</var>}}"#;
const RULE_TO: &str = r#"To %{dest}%{dest_device?, interface <var>%{dest_device}</var>}%{dest_ip?, IP %{dest_ip#%{next?, }<var%{item.inv? data-tooltip="Match IP addresses except %{item.val}."}>%{item.ival}</var>}}%{dest_port?, port %{dest_port#%{next?, }<var%{item.inv? data-tooltip="Match ports except %{item.val}."}>%{item.ival}</var>}}"#;
const PROTO: &str = r#"Forwarded %{ipv6?%{ipv4?<var>IPv4</var> and <var>IPv6</var>:<var>IPv6</var>}:<var>IPv4</var>}%{proto?, protocol %{proto#%{next?, }<var>%{item.name}</var>}}%{mark?, mark <var%{mark.inv? data-tooltip="Match fwmarks except %{mark.num}%{mark.mask? with mask %{mark.mask}}.":%{mark.mask? data-tooltip="Mask fwmark value with %{mark.mask} before compare."}}>%{mark.val}</var>}"#;
const FROM: &str = r#"From %{src}%{src_device?, interface <var>%{src_device}</var>}%{src_ip?, IP %{src_ip#%{next?, }<var%{item.inv? data-tooltip="Match IP addresses except %{item.val}."}>%{item.ival}</var>}}%{src_port?, port %{src_port#%{next?, }<var%{item.inv? data-tooltip="Match ports except %{item.val}."}>%{item.ival}</var>}}"#;
const TO: &str = r#"To %{dest}%{dest_device?, via interface <var>%{dest_device}</var>}%{dest_ip?, IP %{dest_ip#%{next?, }<var%{item.inv? data-tooltip="Match IP addresses except %{item.val}."}>%{item.ival}</var>}}%{dest_port?, port %{dest_port#%{next?, }<var%{item.inv? data-tooltip="Match ports except %{item.val}."}>%{item.ival}</var>}}"#;
const RATE: &str = r#"Limit matching to <var>%{limit.num}</var> packets per <var>%{limit.unit}</var>%{limit.burst? burst <var>%{limit.burst}</var>}"#;

const INCOMING: &str = r#"Incoming %{ipv6?%{ipv4?<var>IPv4</var> and <var>IPv6</var>:<var>IPv6</var>}:<var>IPv4</var>}%{proto?, protocol %{proto#%{next?, }%{item.types?<var class="cbi-tooltip-container">%{item.name}<span class="cbi-tooltip">ICMP with types %{item.types#%{next?, }<var>%{item}</var>}</span></var>:<var>%{item.name}</var>}}}%{mark?, mark <var%{mark.inv? data-tooltip="Match fwmarks except %{mark.num}%{mark.mask? with mask %{mark.mask}}.":%{mark.mask? data-tooltip="Mask fwmark value with %{mark.mask} before compare."}}>%{mark.val}</var>}%{helper?, helper %{helper.inv?<var data-tooltip="Match any helper except &quot;%{helper.name}&quot;">%{helper.val}</var>:<var data-tooltip="%{helper.name}">%{helper.val}</var>}}"#;
const CLIENT: &str = r#"From %{src}%{src_ip?, IP %{src_ip#%{next?, }<var%{item.inv? data-tooltip="Match IP addresses except %{item.val}."}>%{item.ival}</var>}}%{src_port?, port %{src_port#%{next?, }<var%{item.inv? data-tooltip="Match ports except %{item.val}."}>%{item.ival}</var>}}%{src_mac?, MAC %{src_mac#%{next?, }<var%{item.inv? data-tooltip="Match MACs except %{item.val}%{item.hint.name? a.k.a. %{item.hint.name}}.":%{item.hint.name? data-tooltip="%{item.hint.name}"}}>%{item.ival}</var>}}"#;
const LOCAL: &str = r#"To %{dest}%{dest_ip?, IP %{dest_ip#%{next?, }<var%{item.inv? data-tooltip="Match IP addresses except %{item.val}."}>%{item.ival}</var>}}%{dest_port?, port %{dest_port#%{next?, }<var%{item.inv? data-tooltip="Match ports except %{item.val}."}>%{item.ival}</var>}}"#;
const FORWARD: &str = r#"<var data-tooltip="DNAT">Forward</var> to %{dest}%{dest_ip? IP <var>%{dest_ip}</var>}%{dest_port? port <var>%{dest_port}</var>}"#;

fn source_macs(row: &Json, hosts: &Json) -> Value {
    Items(
        values(row, "src_mac")
            .into_iter()
            .map(|mac| {
                let raw = mac.to_ascii_uppercase();
                let address = positive(&raw);
                let mut fields = vec![("inv", Flag(address != raw)), ("val", Text(address.into()))];
                if let Some(name) = hosts.get(address).and_then(|host| text(host, "name")) {
                    fields.push(("hint", Fields(vec![("name", Text(name.to_owned()))])));
                }
                fields.push(("ival", Text(raw)));
                Fields(fields)
            })
            .collect(),
    )
}

fn helper_name<'a>(key: &str, helpers: &'a Json) -> &'a str {
    helpers
        .get("result")
        .and_then(Json::as_array)
        .unwrap_or_default()
        .iter()
        .find(|h| text(h, "name").is_some_and(|s| s.eq_ignore_ascii_case(key)))
        .and_then(|h| text(h, "description"))
        .unwrap_or_default()
}

fn helper(raw: &str, helpers: &Json) -> Value {
    let key = positive(raw);
    let name = helper_name(key, helpers);
    Fields(vec![
        ("val", Text(raw.to_ascii_uppercase())),
        ("inv", Flag(raw != key)),
        ("name", Text(name.into())),
    ])
}

enum Spot {
    From,
    To,
    Forward,
}

fn tagged(p: &Page, template: &str, spot: Spot, zone: &str, fields: &Value) -> String {
    let key = match spot {
        Spot::From => "%{src}",
        Spot::To | Spot::Forward => "%{dest}",
    };
    let localized = p.lang.tr(template);
    let (a, b) = localized.split_once(key).unwrap_or((localized, ""));
    let label = if zone.is_empty() {
        "this device"
    } else {
        "any zone"
    };
    format!(
        "<span>{}{}{}</span>",
        markup(a, fields),
        badge(p, zone, label, spot),
        markup(b, fields)
    )
}

pub(super) fn matches(p: &Page, row: &Json, kind: Kind, helpers: &Json, hosts: &Json) -> String {
    let forward = kind == Kind::Forward;
    let rule = kind == Kind::Traffic;
    let val = |name| text(row, name).unwrap_or_default();
    let default6 = if forward {
        val("dest_ip").contains(':')
    } else {
        ["src_ip", "dest_ip", "snat_ip"]
            .iter()
            .any(|key| val(key).contains(':'))
    };
    let (ipv4, ipv6) = match val("family").to_ascii_lowercase().as_str() {
        "all" | "*" | "any" => (true, true),
        "ipv6" => (false, true),
        "" if rule => (true, true),
        "" => (!default6, default6),
        _ => (true, false),
    };
    let protos = values(row, "proto")
        .into_iter()
        .filter(|v| !matches!(*v, "any" | "*" | "all"))
        .map(|v| {
            let label = protocol(v).map_or(v, |(_, title)| title);
            let mut fields = vec![("name", Text(label.to_owned()))];
            if (forward || rule) && matches!(label, "ICMP" | "IPv6-ICMP") {
                fields.push((
                    "types",
                    Items(
                        values(row, "icmp_type")
                            .into_iter()
                            .map(|k| Text(k.into()))
                            .collect(),
                    ),
                ));
            }
            Fields(fields)
        })
        .collect();
    let mut attrs = vec![
        ("ipv4", Flag(ipv4)),
        ("ipv6", Flag(ipv6)),
        ("proto", Items(protos)),
        ("src_ip", inverted(row, "src_ip")),
        (
            "dest_ip",
            inverted(row, if forward { "src_dip" } else { "dest_ip" }),
        ),
        ("src_port", inverted(row, "src_port")),
        (
            "dest_port",
            inverted(row, if forward { "src_dport" } else { "dest_port" }),
        ),
    ];
    if rule {
        attrs.extend([
            ("src", Flag(!val("src").is_empty())),
            ("dest", Flag(!val("dest").is_empty())),
        ]);
        let raw = val("dscp");
        let key = positive(raw);
        if dscp(key) {
            let mut fields = vec![("val", Text(raw.into())), ("inv", Flag(key != raw))];
            if let Some(number) = word(key) {
                fields.push(("num", Text(format!("0x{number:02X}"))));
            } else {
                fields.push(("name", Text(key.into())));
            }
            attrs.push(("dscp", Fields(fields)));
        }
        let device = match val("direction") {
            "in" => Some("src_device"),
            "out" => Some("dest_device"),
            _ => None,
        };
        if let Some(name) = device {
            attrs.push((name, Text(val("device").into())));
        }
    } else {
        attrs.push(("dest_device", Text(val("device").into())));
    }
    if forward || rule {
        attrs.push(("src_mac", source_macs(row, hosts)));
        if !val("helper").is_empty() {
            attrs.push(("helper", helper(val("helper"), helpers)));
        }
    }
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
    let (headline, from, src, to, dest) = match kind {
        Kind::Forward => (INCOMING, CLIENT, val("src"), LOCAL, ""),
        Kind::Source => (PROTO, FROM, "*", TO, val("src")),
        Kind::Traffic => (RULE, RULE_FROM, val("src"), RULE_TO, val("dest")),
    };
    let mut out = format!(
        "<small><span>{}</span><br>{}<br>{}<br>",
        markup(p.lang.tr(headline), &fields),
        tagged(p, from, Spot::From, src, &fields),
        tagged(p, to, Spot::To, dest, &fields)
    );
    if rate.is_some() {
        let _ = write!(out, "<span>{}</span>", markup(p.lang.tr(RATE), &fields));
    }
    out.push_str("</small>");
    out
}

pub(super) fn rule_action(p: &Page, row: &Json, helpers: &Json) -> String {
    let get = |key| text(row, key).unwrap_or_default();
    let msg = match get("target") {
        "DROP" => r#"<var data-tooltip="DROP">Drop</var> %{src?%{dest?forward:input}:output}"#,
        "ACCEPT" => {
            r#"<var data-tooltip="ACCEPT">Accept</var> %{src?%{dest?forward:input}:output}"#
        }
        "REJECT" => {
            r#"<var data-tooltip="REJECT">Reject</var> %{src?%{dest?forward:input}:output}"#
        }
        "NOTRACK" => {
            r#"<var data-tooltip="NOTRACK">Do not track</var> %{src?%{dest?forward:input}:output}"#
        }
        "HELPER" => {
            r#"<var data-tooltip="HELPER">Assign conntrack</var> helper <var%{helper_name? data-tooltip="%{helper_name}"}>%{set_helper}</var>"#
        }
        "MARK" => {
            r#"<var data-tooltip="MARK">%{set_mark?Assign:XOR}</var> firewall mark <var>%{set_mark?:%{set_xmark}}</var>"#
        }
        "DSCP" => {
            r#"<var data-tooltip="DSCP">Assign DSCP</var> classification <var>%{set_dscp}</var>"#
        }
        unknown => return escape(unknown),
    };
    let name = get("set_helper");
    let fields = Fields(vec![
        ("src", Flag(!get("src").is_empty())),
        ("dest", Flag(!get("dest").is_empty())),
        ("set_helper", Text(name.to_ascii_uppercase())),
        ("helper_name", Text(helper_name(name, helpers).into())),
        ("set_mark", Text(get("set_mark").into())),
        ("set_xmark", Text(get("set_xmark").into())),
        ("set_dscp", Text(get("set_dscp").into())),
    ]);
    format!("<span>{}</span>", markup(p.lang.tr(msg), &fields))
}

pub(super) fn forward_action(p: &Page, row: &Json) -> String {
    let fields = Fields(vec![
        (
            "dest_ip",
            Text(
                text(row, "dest_ip")
                    .unwrap_or_default()
                    .to_ascii_lowercase(),
            ),
        ),
        (
            "dest_port",
            Text(text(row, "dest_port").unwrap_or_default().into()),
        ),
    ]);
    format!(
        "<small>{}</small>",
        tagged(
            p,
            FORWARD,
            Spot::Forward,
            text(row, "dest").unwrap_or_default(),
            &fields
        )
    )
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
        let fields = Fields(vec![("mark", Text("<b>%{v}".into()))]);
        assert_eq!(markup("%{mark?:none}", &fields), "&lt;b&gt;%{v}");
        assert_eq!(markup("%{unset?:none}", &fields), "none");
    }
}
