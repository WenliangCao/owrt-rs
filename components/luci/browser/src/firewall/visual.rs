use super::format::{Labels, quantity};
use crate::{html::escape, icons::icon, listen, value::Value};
use std::fmt::Write as _;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement};

const HOOKS: [&str; 6] = [
    "ingress",
    "prerouting",
    "input",
    "forward",
    "output",
    "postrouting",
];

pub(super) struct Chain {
    family: String,
    table: String,
    name: String,
    hook: String,
    priority: f64,
    policy: String,
    bytes: f64,
    rules: usize,
}

impl Chain {
    pub(super) fn new(family: &str, table: &str, data: &Value, rules: &[Value]) -> Self {
        let bytes = rules
            .iter()
            .map(|rule| {
                rule.get("expr")
                    .items()
                    .filter_map(|item| item.get("counter").get("bytes").0.as_f64())
                    .filter(|value| value.is_finite() && *value >= 0.)
                    .sum::<f64>()
            })
            .sum::<f64>();
        Self {
            family: family.into(),
            table: table.into(),
            name: data.get("name").raw(),
            hook: data.get("hook").raw(),
            priority: data.get("prio").number(),
            policy: data.get("policy").0.as_string().unwrap_or_default(),
            bytes,
            rules: rules.len(),
        }
    }

    fn button(&self, index: usize, labels: &Labels) -> String {
        let Self {
            family,
            table,
            name,
            hook,
            priority,
            policy,
            bytes,
            rules,
        } = self;
        let counter = format!("{}B", quantity(*bytes));
        let mode = if hook == "null" || hook.is_empty() {
            String::new()
        } else {
            format!("p{priority:.0} · {}", escape(policy))
        };
        format!(
            r#"<button type="button" data-nft-inspect="{index}"><span><b>{}</b> <small>{} / {}</small></span><small>{mode}</small><span>{rules} {} · <code>{counter}</code> ›</span></button>"#,
            escape(name),
            escape(family),
            escape(table),
            labels.text("nft.rules")
        )
    }
}

pub(super) fn render(labels: &Labels, chains: &[Chain]) -> String {
    let mut bar = String::new();
    let mut stages = String::new();
    let default = HOOKS
        .iter()
        .find(|hook| **hook == "input" && chains.iter().any(|chain| &chain.hook == *hook))
        .copied()
        .or_else(|| {
            HOOKS
                .into_iter()
                .find(|hook| chains.iter().any(|chain| chain.hook == *hook))
        })
        .unwrap_or("input");
    for hook in HOOKS {
        let mut list = chains
            .iter()
            .enumerate()
            .filter(|(_, chain)| chain.hook == hook)
            .collect::<Vec<_>>();
        list.sort_by(|(_, left), (_, right)| left.priority.total_cmp(&right.priority));
        let active = hook == default;
        let name = labels.text(&format!("nft.{hook}"));
        let _ = write!(
            bar,
            r#"<button type="button" data-nft-stage="{hook}" aria-controls="lx-hook-{hook}" aria-pressed="{active}"><b>{name}</b><small>{hook} · {} {}</small></button>"#,
            list.len(),
            labels.text("nft.chains")
        );
        let hidden = if active { "" } else { " hidden" };
        let _ = write!(
            stages,
            r#"<div class="lx-chain-list" id="lx-hook-{hook}"{hidden}>"#
        );
        if list.is_empty() {
            let _ = write!(
                stages,
                r#"<p class="lx-empty">{}</p>"#,
                labels.text("nft.empty")
            );
        }
        for (index, chain) in list {
            stages.push_str(&chain.button(index, labels));
        }
        stages.push_str("</div>");
    }
    let mut ranked = chains
        .iter()
        .enumerate()
        .filter(|(_, chain)| chain.bytes > 0.)
        .collect::<Vec<_>>();
    ranked.sort_by(|(_, left), (_, right)| right.bytes.total_cmp(&left.bytes));
    let ranks: String = if ranked.is_empty() {
        format!(r#"<p class="lx-empty">{}</p>"#, labels.text("nft.zero"))
    } else {
        ranked
            .into_iter()
            .take(8)
            .map(|(index, chain)| chain.button(index, labels))
            .collect()
    };
    format!(
        r##"<div id="lx-nft-modes" role="group"><button type="button" data-nft-mode="visual" aria-pressed="true">{}</button><button type="button" data-nft-mode="raw" aria-pressed="false">{}</button></div>
<div id="lx-nft-visual"><section class="lx-card"><header>{}<h2>{}</h2></header><div class="lx-nft-pipeline">{bar}</div>{stages}</section>
<section class="lx-card"><header>{}<h2>{}</h2></header><div class="lx-chain-list">{ranks}</div></section>
<section id="lx-nft-inspector" class="lx-card" tabindex="-1" hidden><header>{}<h2>{}</h2><button id="lx-nft-open" type="button">{}</button><button id="lx-nft-close" type="button">{}</button></header><div></div></section></div>"##,
        labels.text("visual"),
        labels.text("raw"),
        icon("topology"),
        labels.text("pipeline"),
        icon("traffic"),
        labels.text("ranking"),
        icon("firewall"),
        labels.text("nft.inspect"),
        labels.text("raw"),
        labels.text("dismiss")
    )
}

fn show(view: &Element, visual: bool) -> Result<(), JsValue> {
    for (mode, active) in [("visual", visual), ("raw", !visual)] {
        if let Some(content) = view.query_selector(&format!("#lx-nft-{mode}"))? {
            content.toggle_attribute_with_force("hidden", !active)?;
        }
        if let Some(button) = view.query_selector(&format!(r#"[data-nft-mode="{mode}"]"#))? {
            button.set_attribute("aria-pressed", &active.to_string())?;
        }
    }
    Ok(())
}

fn stage(view: &Element, target: &str) -> Result<(), JsValue> {
    for hook in HOOKS {
        if let Some(button) = view.query_selector(&format!(r#"[data-nft-stage="{hook}"]"#))? {
            button.set_attribute("aria-pressed", &(hook == target).to_string())?;
        }
        if let Some(panel) = view.query_selector(&format!("#lx-hook-{hook}"))? {
            panel.toggle_attribute_with_force("hidden", hook != target)?;
        }
    }
    Ok(())
}

fn reveal(view: &Element, chain: &Element) -> Result<(), JsValue> {
    show(view, false)?;
    chain.set_attribute("open", "")?;
    chain.scroll_into_view();
    if let Some(summary) = chain
        .query_selector("summary")?
        .and_then(|node| node.dyn_into::<HtmlElement>().ok())
    {
        summary.focus()?;
    }
    Ok(())
}

fn hash_chain(view: &Element, hash: &str) -> Option<Element> {
    let decoded = js_sys::decode_uri_component(hash.strip_prefix('#')?)
        .ok()?
        .as_string()?;
    let anchor = view.owner_document()?.get_element_by_id(&decoded)?;
    if !view.contains(Some(&anchor)) {
        return None;
    }
    anchor.closest(".nft-chain").ok().flatten()
}

fn click(event: web_sys::Event) -> Result<(), JsValue> {
    let Some(view) = event
        .current_target()
        .and_then(|node| node.dyn_into::<Element>().ok())
    else {
        return Ok(());
    };
    let Some(target) = event
        .target()
        .and_then(|node| node.dyn_into::<Element>().ok())
    else {
        return Ok(());
    };
    if let Some(button) = target.closest("[data-nft-mode]")? {
        return show(
            &view,
            button.get_attribute("data-nft-mode").as_deref() == Some("visual"),
        );
    }
    if let Some(button) = target.closest("[data-nft-stage]")?
        && let Some(hook) = button.get_attribute("data-nft-stage")
    {
        return stage(&view, &hook);
    }
    let Some(panel) = view.query_selector("#lx-nft-inspector")? else {
        return Ok(());
    };
    if let Some(index) = target
        .closest("[data-nft-inspect]")?
        .and_then(|button| button.get_attribute("data-nft-inspect"))
        .and_then(|value| value.parse::<usize>().ok())
    {
        let selector = format!("#lx-chain-{index}");
        if let Some(chain) = view.query_selector(&selector)?
            && let Some(content) = panel.query_selector(":scope > div")?
        {
            content.set_inner_html(&chain.inner_html());
            if let Some(summary) = content.query_selector("summary")? {
                let heading = view
                    .owner_document()
                    .ok_or(JsValue::NULL)?
                    .create_element("h3")?;
                heading.set_text_content(summary.text_content().as_deref());
                summary.replace_with_with_node_1(&heading)?;
            }
            panel.set_attribute("data-chain", &index.to_string())?;
            panel.remove_attribute("hidden")?;
            panel.scroll_into_view();
            panel.unchecked_ref::<HtmlElement>().focus()?;
        }
    } else if target.closest("#lx-nft-close")?.is_some() {
        panel.set_attribute("hidden", "")?;
        if let Some(button) = view
            .query_selector(r#"[data-nft-stage][aria-pressed="true"]"#)?
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
        {
            button.focus()?;
        }
    } else if target.closest("#lx-nft-open")?.is_some() {
        if let Some(index) = panel
            .get_attribute("data-chain")
            .and_then(|value| value.parse::<usize>().ok())
            && let Some(chain) = view.query_selector(&format!("#lx-chain-{index}"))?
        {
            reveal(&view, &chain)?;
        }
    } else if let Some(link) = target
        .closest("a")?
        .and_then(|link| link.get_attribute("href"))
        && let Some(chain) = hash_chain(&view, &link)
    {
        reveal(&view, &chain)?;
    }
    Ok(())
}

pub(super) fn activate(view: &Element) -> Result<(), JsValue> {
    if let Some(hash) = web_sys::window().and_then(|window| window.location().hash().ok())
        && let Some(chain) = hash_chain(view, &hash)
    {
        reveal(view, &chain)?;
    }
    listen(view, "click", |event| {
        let _ = click(event);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_hook_order_from_counter_ranking_and_escapes_chain_names() {
        let chain = |name: &str, priority, bytes| Chain {
            family: "inet".into(),
            table: "fw4".into(),
            name: name.into(),
            hook: "input".into(),
            priority,
            bytes,
            policy: "accept".into(),
            rules: 1,
        };
        let html = render(
            &Labels(Default::default()),
            &[
                chain("high-priority <input>", -100., 32.),
                chain("more bytes", 0., 2048.),
                chain("no hits", 20., 0.),
            ],
        );
        assert!(html.contains("high-priority &lt;input&gt;"));
        let input = html
            .split_once(r#"id="lx-hook-input">"#)
            .unwrap()
            .1
            .split_once("</div>")
            .unwrap()
            .0;
        assert!(input.find("high-priority").unwrap() < input.find("more bytes").unwrap());
        let ranking = html
            .split_once("<h2>ranking</h2>")
            .unwrap()
            .1
            .split_once("</section>")
            .unwrap()
            .0;
        assert!(ranking.find("more bytes").unwrap() < ranking.find("high-priority").unwrap());
        assert!(!ranking.contains("no hits"));
    }
}
