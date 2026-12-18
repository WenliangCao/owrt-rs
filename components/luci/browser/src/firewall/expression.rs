//! nft's JSON is an expression tree, not the displayed rule order.
//! A verdict map contributes both a match and zero or more actions.
use super::{
    format::{Labels, quantity},
    value::Value,
};
use crate::html::escape;
use std::fmt::Write as _;

fn badge(value: &str) -> String {
    format!(r#"<span class="ifacebadge">{value}</span>"#)
}

fn key(kind: &str, spec: &Value) -> Option<String> {
    match kind {
        "meta" | "ct" | "rt" => Some(format!("{kind}.{}", spec.get("key").raw())),
        "tcp option" => Some(format!(
            "tcpoption.{}.{}",
            spec.get("name").raw(),
            spec.get("field").raw()
        )),
        "reject" => Some(format!("reject.{}", spec.get("type").raw())),
        _ => None,
    }
}

impl Labels {
    fn translated(&self, id: &str) -> String {
        self.get(&format!("field.{id}"))
            .unwrap_or_else(|| format!("<em>{}</em>", escape(id)))
    }

    fn operand(&self, v: &Value, hint: Option<&str>, depth: u8) -> String {
        if depth >= 32 {
            return v.text();
        }
        let inner = |a: &Value| self.operand(a, hint, depth + 1);
        let (tag, arg) = if v.is_list() {
            ("list".to_owned(), v.clone())
        } else if let Some(kv) = v.entry() {
            kv
        } else {
            return hint
                .and_then(|k| self.get(&format!("field.{k}.{}", v.raw())))
                .unwrap_or_else(|| v.text());
        };
        let kind = tag.as_str();
        match kind {
            "prefix" => format!("{}/{}", arg.get("addr").text(), arg.get("len").text()),
            // Each set gets a preview and a tooltip. Never recursively
            // duplicate both projections for untrusted nested sets.
            "set" | "list" if depth > 1 => v.text(),
            "set" | "list" => {
                let mut items = Vec::new();
                let mut full = Vec::new();
                for member in arg.items() {
                    let part = self.operand(&member, None, depth + 1);
                    items.push(format!(r#"<span class="nft-set-item">{part}</span>"#));
                    full.push(badge(&part));
                }
                let (left, right) = if kind == "set" {
                    ("{ ", " }")
                } else {
                    ("", "")
                };
                format!(
                    r#"<div class="nft-{kind} cbi-tooltip-container">{left}<span class="nft-{kind}-items">{}</span>{right}<div class="cbi-tooltip">{}</div></div>"#,
                    items.join(", "),
                    full.join("<br>")
                )
            }
            "concat" => arg
                .items()
                .map(|v| self.operand(&v, None, depth + 1))
                .collect::<Vec<_>>()
                .join("+"),
            "range" | "&" | "|" | "^" => {
                let Some((a, b)) = arg.pair() else {
                    return v.text();
                };
                if kind == "range" {
                    return format!("{}-{}", inner(&a), inner(&b));
                }
                let b = if b.is_list() {
                    format!(
                        "({})",
                        b.items().map(|t| t.text()).collect::<Vec<_>>().join("|")
                    )
                } else {
                    inner(&b)
                };
                format!("{} {} {b}", inner(&a), escape(kind))
            }
            "payload" => {
                if arg.get("protocol").truthy() && arg.get("field").truthy() {
                    return self.translated(&format!(
                        "{}.{}",
                        arg.get("protocol").raw(),
                        arg.get("field").raw()
                    ));
                }
                let base = arg.get("base");
                if base.truthy() && arg.get("offset").present() && arg.get("len").present() {
                    let id = format!("field.payload.{}", base.raw());
                    let first = arg.get("offset").number() + 1.0;
                    let last = first + arg.get("len").number();
                    if self.0.contains_key(&id) {
                        self.format(&id, &[&first.to_string(), &last.to_string()])
                    } else {
                        format!("<em>@{},{first},{last}</em>", base.text())
                    }
                } else {
                    "payload: payload".to_owned()
                }
            }
            _ => key(kind, &arg)
                .map(|k| self.translated(&k))
                .unwrap_or_else(|| format!("{}: {}", escape(kind), escape(&arg.compact()))),
        }
    }

    fn comparison(&self, spec: &Value) -> String {
        let left = spec.get("left");
        let right = spec.get("right");
        let hint = left.entry().and_then(|(k, v)| key(&k, &v));
        let op = spec.get("op").raw();
        let is_set =
            right.get("set").present() || right.0.as_string().is_some_and(|s| s.starts_with('@'));
        let op = match op.as_str() {
            "==" if is_set => "in_set",
            "!=" if is_set => "not_in_set",
            "in" if !right.is_map() && !right.is_list() => "==",
            other => other,
        };
        let a = self.operand(&left, None, 0);
        let b = self.operand(&right, hint.as_deref(), 0);
        let id = format!("operator.{op}");
        let text = if self.0.contains_key(&id) {
            self.format(&id, &[&a, &b])
        } else {
            format!("<var>{a}</var> {} <strong>{b}</strong>", escape(op))
        };
        badge(&text)
    }

    fn flags(&self, spec: &Value) -> String {
        let flags = spec
            .get("flags")
            .items()
            .map(|f| {
                self.get(&format!("field.natflag.{}", f.raw()))
                    .unwrap_or_else(|| f.text())
            })
            .collect::<Vec<_>>();
        if flags.is_empty() {
            return String::new();
        }
        let n = flags.len();
        // Empty comments preserve the original adjacent text runs. Joining
        // the punctuation into the label changes subpixel glyph advances.
        let caption = self.format(if n == 1 { "flag" } else { "flags" }, &[&n.to_string()]);
        format!(
            r#"<small class="cbi-tooltip-container"> (<!---->{caption}<!---->)<span class="cbi-tooltip">{}</span></small>"#,
            flags.join("<br>")
        )
    }

    fn nat(&self, kind: &str, spec: &Value) -> String {
        let mut id = kind.to_owned();
        let mut args = Vec::new();
        if matches!(kind, "snat" | "dnat") {
            id.push('.');
            id.push_str(&spec.get("family").raw());
            if spec.get("addr").truthy() {
                id.push_str(".addr");
                args.push(self.operand(&spec.get("addr"), None, 0));
            }
        }
        if kind != "masquerade" && spec.get("port").truthy() {
            id.push_str(".port");
            args.push(self.operand(&spec.get("port"), None, 0));
        }
        let template = format!("action.{id}");
        let label = if self.0.contains_key(&template) {
            self.format(
                &template,
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
            )
        } else {
            escape(&id)
        };
        format!("<span>{label}</span>{}", self.flags(spec))
    }

    fn limit(&self, spec: &Value) -> String {
        let unit = |n: &str| {
            let name = spec.get(n);
            let raw = if name.truthy() {
                name.raw()
            } else {
                "packets".into()
            };
            self.get(&format!("field.unit.{raw}"))
                .unwrap_or_else(|| escape(&raw))
        };
        let amount = |n: &str| {
            format!(
                "{}\u{a0}{}",
                spec.get(n).number(),
                unit(&format!("{n}_unit"))
            )
        };
        let mut id = "action.limit".to_owned();
        if spec.get("inv").truthy() {
            id.push_str(".inv")
        }
        let mut values = vec![amount("rate"), unit("per")];
        if spec.get("burst").truthy() {
            id.push_str(".burst");
            values.push(amount("burst"))
        }
        let label = self.format(&id, &values.iter().map(String::as_str).collect::<Vec<_>>());
        format!(
            r#"<span class="ifacebadge" cbi-tooltip="{}">{label}</span>"#,
            escape(&spec.compact())
        )
    }

    fn action(&self, kind: &str, spec: &Value, table: &str) -> Option<String> {
        let id = format!("action.{kind}");
        let label = match kind {
            "accept" | "notrack" | "drop" | "continue" | "return" => self.text(&id),
            "ct helper" => self.format(&id, &[&spec.text()]),
            "reject" => {
                let key = format!("reject.{}", spec.get("type").raw());
                let name = format!("action.{key}");
                if self.0.contains_key(&name) {
                    self.format(&name, &[&self.operand(&spec.get("expr"), None, 0)])
                } else {
                    escape(&key)
                }
            }
            "jump" | "goto" => {
                let target = spec.get("target").text();
                self.format(&id, &[table, &target, &target])
            }
            "snat" | "dnat" | "redirect" | "masquerade" => self.nat(kind, spec),
            "mangle" => self.format(
                &id,
                &[
                    &self.operand(&spec.get("key"), None, 0),
                    &self.operand(&spec.get("value"), None, 0),
                ],
            ),
            "flow" => self.format(&id, &[spec.get("flowtable").text().trim_start_matches('@')]),
            "log" if spec.get("prefix").truthy() => {
                self.format("action.log.prefix", &[&spec.get("prefix").text()])
            }
            "log" => self.text("action.log"),
            _ => return None,
        };
        Some(badge(&label))
    }

    fn verdict(&self, spec: &Value, table: &str, actions: &mut String) -> String {
        let mut keys = Vec::new();
        for item in spec.get("data").get("set").items() {
            let Some((name, action)) = item.pair() else {
                continue;
            };
            let label = self.operand(&name, None, 0);
            keys.push(format!("<strong>{label}</strong>"));
            if let Some(a) = action.entry().and_then(|(k, v)| self.action(&k, &v, table)) {
                let _ = write!(actions, "<div><span>{label}:</span> {a}</div>");
            } else {
                let _ = write!(
                    actions,
                    r#"<span class="ifacebadge" data-tooltip="{}">{label}:{}</span>"#,
                    escape(&action.compact()),
                    self.operand(&action, None, 0)
                );
            }
        }
        let key = self.format("vmap", &[&self.operand(&spec.get("key"), None, 0)]);
        // Keep the separator as its own text run on wrapped mobile rows.
        badge(&format!(
            "{key}<!----> <span>{}</span>",
            keys.join(&self.text("or"))
        ))
    }

    fn counter(&self, data: &Value) -> String {
        let bytes = quantity(data.get("bytes").number());
        let packets = quantity(data.get("packets").number());
        let label = self.format("counter", &[&packets, &bytes]);
        format!(
            r#"<span class="ifacebadge cbi-tooltip-container nft-counter"><var>{bytes}B</var><div class="cbi-tooltip">{label}</div></span>"#
        )
    }

    pub(super) fn rule(&self, spec: &Value, out: &mut String) {
        let table = spec.get("table").text();
        let mut counters = Vec::new();
        let mut matches = String::new();
        let mut actions = String::new();
        for expr in spec.get("expr").items() {
            if let Some(raw) = expr.0.as_string()
                && let Some(name) = raw.strip_prefix("flow add @")
                && !name.contains(char::is_whitespace)
            {
                actions.push_str(&badge(&self.format("action.flow", &[&escape(name)])));
                continue;
            }
            if expr.get("vmap").present() {
                matches.push_str(&self.verdict(&expr.get("vmap"), &table, &mut actions));
                let counter = expr.get("counter");
                if counter.present() {
                    matches.push_str(&self.counter(&counter))
                }
                continue;
            }
            let Some((k, v)) = expr.entry() else { continue };
            match k.as_str() {
                "counter" => counters.push(self.counter(&v)),
                "match" => matches.push_str(&self.comparison(&v)),
                "limit" => matches.push_str(&self.limit(&v)),
                _ => {
                    if let Some(a) = self.action(&k, &v, &table) {
                        actions.push_str(&a)
                    } else {
                        let _ = write!(
                            matches,
                            r#"<span class="ifacebadge" data-tooltip="{}">{{ <strong>{}</strong> }}</span>"#,
                            escape(&v.compact()),
                            escape(&k)
                        );
                    }
                }
            }
        }
        out.push_str(r#"<tr class="tr"><td class="td" style="width:60%">"#);
        if let Some(comment) = spec.get("comment").0.as_string().filter(|s| !s.is_empty()) {
            let label = self.format(
                "comment",
                &[&escape(comment.strip_prefix("!fw4: ").unwrap_or(&comment))],
            );
            let _ = write!(
                out,
                r#"<span class="ifacebadge cbi-tooltip-container nft-comment"><var>#</var><div class="cbi-tooltip">{label}</div></span>"#
            );
        }
        for counter in counters.iter().rev() {
            out.push_str(counter)
        }
        if matches.is_empty() {
            matches = badge(&format!("<em>{}</em>", self.text("any")))
        }
        let _ = write!(
            out,
            r#"{matches}</td><td class="td" style="width:40%">{actions}</td></tr>"#
        );
    }
}
