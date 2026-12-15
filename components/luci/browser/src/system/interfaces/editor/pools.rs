//! Nested TypedSection: section identity, role and visible fields are per
//! pool, independent of the enclosing network and any sibling pools.
use super::{Editor, Value, attr, child, choices, items, read, value, warn, widgets};
use crate::check::interfaces::{pool_problem, pool_visible};
use js_sys::{Array, Object};
use wasm_bindgen::JsValue;
use web_sys::Element;

fn role(pool: &Element, proto: &str) -> Result<(), JsValue> {
    let Some(input) = pool.query_selector("[data-name=master] input")? else {
        return Ok(());
    };
    if pool.has_attribute("data-master-locked") {
        input.set_attribute("disabled", "")?;
    }
    let master = widgets::checked(&input)?;
    let blocked = master || !matches!(proto, "static" | "none");
    for menu in items(
        pool,
        "[data-name=ra] .cbi-dropdown,[data-name=dhcpv6] .cbi-dropdown,[data-name=ndp] .cbi-dropdown",
    )? {
        if let Some(server) = menu.query_selector("ul:not(.preview) li[data-value=server]")? {
            if blocked {
                if value(&menu)? == "server" {
                    choices::fill(&menu, &Value("hybrid".into()))?;
                }
                server.set_attribute("unselectable", "")?;
            } else {
                server.remove_attribute("unselectable")?;
            }
        }
        let help = child(&menu, "ul:not(.preview) li[data-value=hybrid] > div > span")?;
        if !help.has_attribute("data-downstream") {
            help.set_attribute("data-downstream", &help.inner_html())?;
        }
        let body = if master {
            attr(pool, "data-upstream")?
        } else {
            attr(&help, "data-downstream")?
        };
        if help.inner_html() != body {
            help.set_inner_html(&body);
        }
    }
    Ok(())
}

pub(super) fn collect(
    form: &Editor,
    container: &Element,
    proto: &str,
    first: &mut Option<String>,
) -> Result<JsValue, JsValue> {
    let rows = Array::new();
    for pool in items(container, "[data-pool]")? {
        role(&pool, proto)?;
        let fields = items(&pool, ".cbi-value[data-name]")?;
        let mut values = std::collections::BTreeMap::new();
        for field in &fields {
            values.insert(attr(field, "data-name")?, read(field)?);
        }
        let scalar = values
            .iter()
            .map(|(k, v)| (k.as_str(), v.raw()))
            .collect::<std::collections::BTreeMap<_, _>>();
        let empty = values.get("dns").is_none_or(|v| v.items().next().is_none());
        let entries = Array::new();
        for field in fields {
            let key = attr(&field, "data-name")?;
            let visible = pool_visible(&key, |k| scalar.get(k).map(String::as_str), empty);
            field.class_list().toggle_with_force("hidden", !visible)?;
            if !visible {
                continue;
            }
            let v = values.get(&key).ok_or(JsValue::NULL)?;
            let issue = if v.is_list() {
                v.items().find_map(|value| pool_problem(&key, &value.raw()))
            } else {
                pool_problem(&key, &v.raw())
            };
            warn(form, &field, &key, issue, first)?;
            entries.push(&Array::of2(&key.into(), &v.0));
        }
        rows.push(&Array::of2(
            &attr(&pool, "data-pool")?.into(),
            &Object::from_entries(&entries)?.into(),
        ));
    }
    Ok(Object::from_entries(&rows)?.into())
}
