//! nft lists tables, chains and rules as siblings. Group once, without
//! sorting or inferring a chain's family from its (nonunique) name.
use super::{format::Labels, value::Value, visual};
use crate::html::escape;
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Default)]
struct Table {
    chains: Vec<Value>,
    rules: BTreeMap<String, Vec<Value>>,
}

impl Labels {
    pub(super) fn tables(&self, items: &Value) -> String {
        if !items.is_list() {
            return format!("<em>{}</em>", self.text("none"));
        }
        let mut order = Vec::new();
        let mut contents = BTreeMap::<_, Table>::new();
        for item in items.items() {
            if let Some((kind, spec)) = item.entry() {
                let name = if kind == "table" { "name" } else { "table" };
                let key = (spec.get("family").raw(), spec.get(name).raw());
                match kind.as_str() {
                    "table" => order.push(key),
                    "chain" => contents.entry(key).or_default().chains.push(spec),
                    "rule" => contents
                        .entry(key)
                        .or_default()
                        .rules
                        .entry(spec.get("chain").raw())
                        .or_default()
                        .push(spec),
                    _ => (),
                }
            }
        }
        let mut html = String::from(r#"<div id="lx-nft-raw" hidden>"#);
        let mut chains = Vec::new();
        for key in order {
            let (family, name) = &key;
            let id = format!("table.{family}");
            let title = if self.0.contains_key(&id) && family != "any" {
                self.format(&id, &[&escape(name)])
            } else {
                self.format("table.any", &[&escape(family), &escape(name)])
            };
            let _ = write!(
                html,
                r#"<div class="nft-table"><div class="cbi-section"><h3>{title}</h3></div><div class="nft-chains">"#
            );
            if let Some(mut table) = contents.remove(&key) {
                for spec in table.chains {
                    let rules = table
                        .rules
                        .remove(&spec.get("name").raw())
                        .unwrap_or_default();
                    let index = chains.len();
                    self.chain(&spec, &rules, index, &mut html);
                    chains.push(visual::Chain::new(family, name, &spec, &rules));
                }
            }
            html.push_str("</div></div>");
        }
        html.push_str("</div>");
        if chains.is_empty() {
            return format!("<em>{}</em>", self.text("none"));
        }
        visual::render(self, &chains) + &html
    }

    fn chain(&self, spec: &Value, rules: &[Value], index: usize, out: &mut String) {
        let id = format!("chain.{}", spec.get("type").raw());
        let name = spec.get("name").text();
        let title = self.format(
            if self.0.contains_key(&id) {
                &id
            } else {
                "chain.any"
            },
            &[&name],
        );
        let _ = write!(
            out,
            r#"<details id="lx-chain-{index}" class="nft-chain cbi-section"><summary id="{}.{name}">{title}</summary>"#,
            spec.get("table").text()
        );
        let hook = spec.get("hook");
        if hook.truthy() {
            let policy = spec.get("policy");
            let meaning = self.text(if policy.raw() == "drop" {
                "policy.drop"
            } else {
                "policy.accept"
            });
            let desc = self
                .get(&format!("hook.{}", hook.raw()))
                .filter(|_| hook.raw() != "any")
                .unwrap_or_else(|| self.format("hook.any", &[&hook.text()]));
            let hook = self.format("hook", &[&hook.text(), &desc, &spec.get("prio").text()]);
            let policy = self.format("policy", &[&policy.text(), &meaning]);
            let _ = write!(
                out,
                r#"<div class="nft-chain-hook"><ul><li>{hook}</li><li>{policy}</li></ul></div>"#
            );
        }
        let _ = write!(
            out,
            r#"<table class="nft-rules table cbi-section-table"><tr class="tr table-titles"><th class="th" style="width:60%">{}</th><th class="th" style="width:40%">{}</th></tr>"#,
            self.text("matches"),
            self.text("actions")
        );
        if rules.is_empty() {
            let _ = write!(
                out,
                r#"<tr class="tr"><td class="td center" colspan="3"><em>{}</em></td></tr>"#,
                self.text("empty")
            );
        } else {
            for spec in rules {
                self.rule(spec, out)
            }
        }
        out.push_str("</table></details>");
    }
}
