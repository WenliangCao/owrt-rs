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

pub(super) fn fill(
    form: &Editor,
    panel: &Element,
    id: &str,
    values: &Value,
) -> Result<(), JsValue> {
    let heading = child(panel, "h4")?;
    let name = values.get("name").raw();
    let label = if name.is_empty() {
        form.tr(if attr(panel, "data-kind")? == "redirect" {
            "Unnamed forward"
        } else {
            "Unnamed NAT"
        })
    } else {
        name
    };
    heading.set_text_content(Some(&(heading.text_content().unwrap_or_default() + &label)));
    for field in items(panel, ".cbi-value")? {
        let key = attr(&field, "data-name")?;
        let data = values.get(&key);
        let input = if data.present() {
            data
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
        } else {
            set(&el, "value", &input.0)?;
        }
    }
    validate(form, panel, None)?;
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

pub(super) fn validate(
    form: &Editor,
    panel: &Element,
    changed: Option<&Element>,
) -> Result<bool, JsValue> {
    let raw = |key| value(&get(panel, key)?);
    let proto = raw("proto")?;
    let forward = attr(panel, "data-kind")? == "redirect";
    let target = if forward {
        String::new()
    } else {
        raw("target")?
    };
    let mode = if forward {
        fw::Translation::Forward {
            reflection: checked(&get(panel, "reflection")?)?,
            log: checked(&get(panel, "log")?)?,
        }
    } else {
        fw::Translation::Source(&target)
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
            mark(&el, None)?;
            continue;
        }
        if name == "src_mac" {
            let invalid = widgets::entries(&el)?
                .into_iter()
                .find_map(|s| mode.check(&name, &s));
            let hint = invalid.map(|p| reason(form, p));
            mark(&child(&el, ".add-item input")?, hint.as_deref())?;
            valid &= invalid.is_none();
            continue;
        }
        let v = value(&el)?;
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
            for entry in items(&el, "li[data-family]")? {
                let hide = !family.is_empty()
                    && family != attr(&entry, "data-family")?
                    && !entry.has_attribute("selected");
                entry.class_list().toggle_with_force("hidden", hide)?;
            }
        }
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
    Ok(valid)
}

pub(super) fn read(form: &Editor, panel: &Element) -> Result<Option<JsValue>, JsValue> {
    if !validate(form, panel, None)? {
        return Ok(None);
    }
    let fields = Object::new();
    for field in items(panel, ".cbi-value")? {
        let key = attr(&field, "data-name")?;
        let el = control(&field)?;
        if key == "src_mac" {
            let entries = widgets::entries(&el)?
                .into_iter()
                .map(JsValue::from)
                .collect::<Array>();
            js_sys::Reflect::set(&fields, &key.into(), &entries)?;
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
