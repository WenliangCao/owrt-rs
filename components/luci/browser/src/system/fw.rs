//! Conditional fw4 fields. The DOM is a projection; hidden options are
//! absent from the write even when a user toggled away and back.
use super::{
    Editor, attr, child, choices,
    dialog::set,
    value,
    widgets::{self, checked, items},
};
use crate::{
    check::fw::{self, Problem},
    value::Value,
};
use js_sys::{Array, Object};
use wasm_bindgen::JsValue;
use web_sys::Element;

fn control(field: &Element) -> Result<Element, JsValue> {
    child(field, ".cbi-dynlist,.cbi-dropdown,select,input")
}

/// A zone grid edits the defaults and each inline policy together.
/// Keep modal submissions independent of pending grid changes.
pub(super) fn inline(view: &Element) -> Result<JsValue, JsValue> {
    // Offloading is a second defaults section writing to the same UCI row.
    let mut groups = std::collections::BTreeMap::new();
    for row in items(view, "[data-zone-id]")? {
        let fields = groups
            .entry(attr(&row, "data-zone-id")?)
            .or_insert_with(Object::new);
        for field in items(&row, "[data-name]:not([data-name=_info])")? {
            let key = attr(&field, "data-name")?;
            let v = if key == "offloading_type" {
                choices::read(&control(&field)?)?
            } else {
                widgets::field_value(&field)?
            };
            js_sys::Reflect::set(fields, &key.into(), &v)?;
        }
    }
    let rows = Array::new();
    for (name, fields) in groups {
        rows.push(&Array::of2(&name.into(), &fields));
    }
    Ok(Object::from_entries(&rows)?.into())
}

fn zone_description(form: &Editor, panel: &Element, name: &str) -> Result<(), JsValue> {
    let label = if name.is_empty() {
        form.tr("this new zone")
    } else {
        name.to_owned()
    };
    for mark in items(panel, "[data-zone-caption]")? {
        // Keep the caption as text (never HTML). The original produces one
        // text run including adjacent quotes, which matters for kerning.
        let parent = mark.parent_element().ok_or(JsValue::NULL)?;
        mark.replace_with_with_str_1(&label)?;
        parent.normalize();
    }
    for li in items(
        panel,
        ".cbi-value[data-name=out] li,.cbi-value[data-name=in] li",
    )? {
        if li.get_attribute("data-value").as_deref() == Some(name) {
            li.remove();
        }
    }
    Ok(())
}

fn zone_valid(form: &Editor, panel: &Element) -> Result<bool, JsValue> {
    let hide_helpers = checked(&get(panel, "auto_helper")?)?;
    let hide_limit = value(&get(panel, "log")?)?.is_empty();
    for (key, hide) in [("helper", hide_helpers), ("log_limit", hide_limit)] {
        child(panel, &format!(".cbi-value[data-name={key}]"))?
            .class_list()
            .toggle_with_force("hidden", hide)?;
    }
    let mut valid = true;
    for input in items(
        panel,
        "[data-name=name] .cbi-input-text,.cbi-dynlist .add-item input",
    )? {
        valid &= form.mark(&input)?.is_none();
    }
    let net = get(panel, "network")?;
    let invalid = value(&net)?
        .split_ascii_whitespace()
        .find_map(|s| fw::zone_problem("network", s));
    let hint = invalid.map(|s| reason(form, Problem::Expected(s)));
    mark(&net, hint.as_deref())?;
    sync_errors(form, panel)?;
    Ok(valid && invalid.is_none())
}

pub(super) fn fill(
    form: &Editor,
    panel: &Element,
    id: &str,
    values: &Value,
) -> Result<(), JsValue> {
    let heading = child(panel, "h4")?;
    let kind = attr(panel, "data-kind")?;
    let existing_rule = kind == "rule" && panel.has_attribute("data-edit");
    let name = values.get("name").raw();
    if kind == "zone" {
        zone_description(form, panel, &name)?;
        for key in ["masq", "masq6"] {
            if !values.get(&format!("warn_{key}")).present() {
                child(panel, &format!("[data-name={key}] .cbi-tooltip-container"))?.remove();
            }
        }
    } else {
        let label = if name.is_empty() {
            form.tr(match kind.as_str() {
                "redirect" => "Unnamed forward",
                "rule" => "Unnamed rule",
                _ => "Unnamed NAT",
            })
        } else {
            name
        };
        heading.set_text_content(Some(&(heading.text_content().unwrap_or_default() + &label)));
    }
    for field in items(panel, ".cbi-value[data-default]")? {
        let key = attr(&field, "data-name")?;
        let data = values.get(&key);
        let input = if data.present() {
            data
        } else if existing_rule && matches!(key.as_str(), "src" | "dest") {
            Value("".into())
        } else {
            Value(attr(&field, "data-default")?.into())
        };
        let el = control(&field)?;
        let widget = format!("widget.cbid.firewall.{id}.{key}");
        el.set_id(&widget);
        child(&field, ".cbi-value-title")?.set_attribute("for", &widget)?;
        if el.class_list().contains("cbi-dynlist") {
            for item in input.items() {
                widgets::append_choice(&el, &item.raw(), false)?;
            }
        } else if el.class_list().contains("cbi-dropdown") {
            choices::fill(&el, &input)?;
        } else if el.matches("input[type=checkbox]")? {
            set(&el, "checked", &(input.raw() == "1").into())?;
            child(&field, ".cbi-checkbox label")?.set_attribute("for", &widget)?;
        } else if key != "set_helper" || !input.raw().is_empty() {
            set(&el, "value", &input.0)?;
        }
    }
    if existing_rule && values.get("src").raw().is_empty() {
        output_zone(form, panel, true, false)?;
    }
    validate(form, panel, None)?;
    Ok(())
}

// Selecting device output changes the *available* destinations as well
// as the heading. Like the original selector, the removed local entry
// does not return until the dialog is reconstructed.
fn output_zone(form: &Editor, panel: &Element, local: bool, change: bool) -> Result<(), JsValue> {
    let field = child(panel, ".cbi-value[data-name=dest]")?;
    let dest = control(&field)?;
    child(&field, ".cbi-value-title")?.set_text_content(Some(&form.tr(if local {
        "Output zone"
    } else {
        "Destination zone"
    })));
    if local {
        if change && value(&dest)?.is_empty() {
            choices::fill(&dest, &Value("*".into()))?;
        }
        if let Some(empty) = dest.query_selector(r#"li[data-value=""]"#)? {
            empty.remove();
        }
        if let Some(suffix) = dest.query_selector(r#"li[data-value="*"] > span > span"#)? {
            suffix.remove();
        }
    }
    Ok(())
}

fn reason(form: &Editor, problem: Problem) -> String {
    let expect = |s: &str| form.tr("Expecting: %s").replace("%s", s);
    match problem {
        Problem::Expected(s) => expect(&form.tr(s)),
        Problem::Negated(s) => expect(
            &form
                .tr("Potential negation of: %s")
                .replace("%s", &form.tr(s)),
        ),
        Problem::Message(s) => form.tr(s),
    }
}

fn mark(el: &Element, text: Option<&str>) -> Result<(), JsValue> {
    el.class_list()
        .toggle_with_force("cbi-input-invalid", text.is_some())?;
    if let Some(text) = text {
        el.set_attribute("data-tooltip", text)?;
        el.set_attribute("data-tooltip-style", "error")
    } else {
        el.remove_attribute("data-tooltip")?;
        el.remove_attribute("data-tooltip-style")
    }
}

fn get(panel: &Element, name: &str) -> Result<Element, JsValue> {
    control(&child(panel, &format!(".cbi-value[data-name={name}]"))?)
}

fn filter_addresses(el: &Element, family: &str) -> Result<(), JsValue> {
    for entry in items(el, "li[data-family]")? {
        let hide = !family.is_empty()
            && family != attr(&entry, "data-family")?
            && !entry.has_attribute("selected");
        entry.class_list().toggle_with_force("hidden", hide)?;
    }
    Ok(())
}

// Bootstrap shows counts on inactive tabs. A badge is presentation only:
// it must never make hidden controls part of the submitted policy.
fn sync_errors(form: &Editor, panel: &Element) -> Result<(), JsValue> {
    for pane in items(panel, "div[data-tab-title]")? {
        let name = attr(&pane, "data-tab")?;
        let tab = child(panel, &format!(".cbi-tabmenu li[data-tab={name}]"))?;
        let count = pane.query_selector_all(".cbi-input-invalid")?.length();
        if count == 0 {
            tab.remove_attribute("data-errors")?;
            tab.remove_attribute("data-tooltip")?;
            tab.remove_attribute("data-tooltip-style")?;
        } else {
            let value = count.to_string();
            tab.set_attribute("data-errors", &value)?;
            tab.set_attribute(
                "data-tooltip",
                &form.tr("%d invalid field(s)").replace("%d", &value),
            )?;
            tab.set_attribute("data-tooltip-style", "error")?;
        }
    }
    Ok(())
}

pub(super) fn validate(
    form: &Editor,
    panel: &Element,
    changed: Option<&Element>,
) -> Result<bool, JsValue> {
    if panel.get_attribute("data-kind").as_deref() == Some("zone") {
        return zone_valid(form, panel);
    }
    let raw = |key| value(&get(panel, key)?);
    let proto = raw("proto")?;
    let kind = attr(panel, "data-kind")?;
    let forward = kind == "redirect";
    let rule = kind == "rule";
    if rule
        && let Some(el) = changed
        && el.closest(".cbi-value[data-name=src]")?.is_some()
    {
        output_zone(form, panel, raw("src")?.is_empty(), true)?;
    }
    let target = if forward {
        String::new()
    } else {
        raw("target")?
    };
    let mode = if forward {
        fw::Policy::Forward {
            reflection: checked(&get(panel, "reflection")?)?,
            log: checked(&get(panel, "log")?)?,
        }
    } else if rule {
        fw::Policy::Traffic {
            target: fw::Target::parse(&target).ok_or(JsValue::NULL)?,
            device: !raw("direction")?.is_empty(),
            log: checked(&get(panel, "log")?)?,
        }
    } else {
        fw::Policy::Source(&target)
    };
    let limit = raw("limit")?;
    let family = raw("family")?;
    let mut valid = true;
    let mut address_valid = true;
    for field in items(panel, ".cbi-value")? {
        let name = attr(&field, "data-name")?;
        let el = control(&field)?;
        let active = mode.visible(&name, &proto, &limit);
        field.class_list().toggle_with_force("hidden", !active)?;
        if !active {
            // The upstream tab count retains the last validation of a
            // field while it is hidden. Revalidate it when it reappears.
            continue;
        }
        if el.class_list().contains("cbi-dynlist") {
            if name != "src_mac" {
                filter_addresses(&el, &family)?;
            }
            let pending = child(&el, ".add-item input")?;
            let typed = if rule && name == "src_mac" {
                fw::rule_mac_error(&value(&pending)?).map(Problem::Expected)
            } else {
                None
            };
            let invalid = typed.or(widgets::entries(&el)?
                .into_iter()
                .find_map(|s| mode.check(&name, &s)));
            let hint = invalid.map(|p| reason(form, p));
            mark(&pending, hint.as_deref())?;
            valid &= invalid.is_none();
            continue;
        }
        let v = value(&el)?;
        if name == "device" && v.is_empty() && changed.is_some() {
            mark(&el, None)?;
            continue;
        }
        if name == "helper" && !v.is_empty() {
            let name = fw::positive(&v);
            let known = items(&el, "li[data-helper]")?
                .iter()
                .any(|e| e.get_attribute("data-value").as_deref() == Some(name));
            if !known {
                let msg = form
                    .tr(r#"Unknown or not installed conntrack helper "%s""#)
                    .replace("%s", name);
                mark(&el, Some(&msg))?;
                valid = false;
                continue;
            }
        }
        let issue = if name == "proto" && v.split_whitespace().any(|k| fw::protocol(k).is_none()) {
            Some(Problem::Message("Unrecognized protocol"))
        } else {
            mode.check(&name, &v)
        };
        if issue.is_some()
            && (name == "dest_ip" || !forward && matches!(name.as_str(), "src_ip" | "snat_ip"))
        {
            address_valid = false;
        }
        valid &= issue.is_none();
        let hint = issue.map(|p| reason(form, p));
        mark(&el, hint.as_deref())?;
        if name == "dest_ip" || !forward && name == "src_ip" {
            filter_addresses(&el, &family)?;
        }
    }
    if rule {
        sync_errors(form, panel)?;
        return Ok(valid);
    }
    let ip = if target == "SNAT" {
        raw("snat_ip")?
    } else {
        String::new()
    };
    let required = target == "SNAT" && (!fw::ports(&proto) || raw("snat_port")?.is_empty());
    let conflict = if forward {
        fw::forward_address(&family, &raw("dest_ip")?)
    } else {
        fw::rewrite(&family, &raw("src_ip")?, &raw("dest_ip")?, &ip, required)
    };
    if address_valid && let Some(error) = conflict {
        let key = changed
            .and_then(|el| el.closest("[data-name]").ok().flatten())
            .and_then(|el| el.get_attribute("data-name"));
        let field = match key.as_deref() {
            Some("dest_ip") if forward => "dest_ip",
            Some(k @ ("src_ip" | "dest_ip" | "snat_ip" | "target" | "family"))
                if !forward && error != fw::REQUIRED =>
            {
                k
            }
            _ if error == fw::REQUIRED => "snat_ip",
            _ => "family",
        };
        mark(&get(panel, field)?, Some(&form.tr(error)))?;
        valid = false;
    }
    sync_errors(form, panel)?;
    Ok(valid)
}

pub(super) fn read(form: &Editor, panel: &Element) -> Result<Option<JsValue>, JsValue> {
    if !validate(form, panel, None)? {
        return Ok(None);
    }
    let fields = Object::new();
    let zone = attr(panel, "data-kind")? == "zone";
    for field in items(panel, ".cbi-value[data-default]")? {
        let key = attr(&field, "data-name")?;
        let el = control(&field)?;
        if el.class_list().contains("cbi-dynlist") {
            let entries = widgets::entries(&el)?
                .into_iter()
                .map(JsValue::from)
                .collect::<Array>();
            js_sys::Reflect::set(&fields, &key.into(), &entries)?;
            continue;
        }
        if zone && el.has_attribute("multiple") {
            let v = if field.class_list().contains("hidden") {
                Array::new().into()
            } else {
                choices::read(&el)?
            };
            js_sys::Reflect::set(&fields, &key.into(), &v)?;
            continue;
        }
        let v = if field.class_list().contains("hidden") {
            String::new()
        } else if el.matches("input[type=checkbox]")? {
            u8::from(checked(&el)?).to_string()
        } else {
            value(&el)?
        };
        js_sys::Reflect::set(&fields, &key.into(), &v.into())?;
    }
    Ok(Some(fields.into()))
}
