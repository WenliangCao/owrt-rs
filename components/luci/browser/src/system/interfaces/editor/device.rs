//! Device-level validation uses the very same option projection as CGI.
use super::{Editor, attr, child, dialog, items, read, tabs, value, vlans, warn, widgets};
use crate::check::device::{problem, visible};
use js_sys::{Array, Object};
use std::collections::BTreeMap;
use wasm_bindgen::JsValue;
use web_sys::Element;

fn suggest(form: &Editor, panel: &Element) -> Result<(), JsValue> {
    let kind = value(&child(panel, "[data-name=type] select")?)?;
    let input = child(panel, "[data-name=name_complex] input")?;
    if !input.has_attribute("disabled") && !input.has_attribute("data-edited") {
        let base = value(&child(panel, "[data-name=ifname_single] .cbi-dropdown")?)?;
        if !base.is_empty() && base != "-" {
            if matches!(kind.as_str(), "8021q" | "8021ad") {
                let vid = value(&child(panel, "[data-name=vid] input")?)?;
                if let Ok(n) = vid.parse::<u16>() {
                    dialog::set(&input, "value", &format!("{base}.{n}").into())?;
                }
            }
            if kind == "macvlan" {
                let names = items(
                    &form.view,
                    "#cbi-network-device tr[data-sid] td[data-name=name]",
                )?
                .into_iter()
                .filter_map(|v| v.text_content())
                .collect::<Vec<_>>();
                let index = (0..=names.len())
                    .find(|i| !names.iter().any(|n| n.trim() == format!("{base}mac{i}")))
                    .unwrap_or_default();
                dialog::set(&input, "value", &format!("{base}mac{index}").into())?;
            }
        }
    }
    let router = child(panel, "[data-name=multicast_querier] input")?;
    if !router.has_attribute("data-edited") && !router.has_attribute("data-configured") {
        let snoop = widgets::checked(&child(panel, "[data-name=igmp_snooping] input")?)?;
        dialog::set(&router, "checked", &snoop.into())?;
    }
    Ok(())
}

pub(super) fn validate(
    form: &Editor,
    panel: &Element,
    submitting: bool,
) -> Result<Option<JsValue>, JsValue> {
    suggest(form, panel)?;
    let options = items(panel, ".cbi-value[data-name]:not([data-name=bridge-vlan])")?;
    let mut fields = BTreeMap::new();
    for field in &options {
        fields.insert(attr(field, "data-name")?, read(field)?);
    }
    let selected = fields
        .iter()
        .map(|(k, v)| (k.as_str(), v.raw()))
        .collect::<BTreeMap<_, _>>();
    let shown = |key: &str| visible(key, |k| selected.get(k).map(String::as_str));
    let mut first = None;
    let result = Array::new();
    for field in options {
        let key = attr(&field, "data-name")?;
        let active = shown(&key);
        field.class_list().toggle_with_force("hidden", !active)?;
        if !active {
            continue;
        }
        let raw = fields.get(&key).ok_or(JsValue::NULL)?;
        let issue = if raw.is_list() {
            raw.items().find_map(|v| problem(&key, &v.raw()))
        } else if !submitting
            && !matches!(key.as_str(), "vid" | "name_complex")
            && (raw.raw().is_empty() || raw.raw() == "-")
        {
            None
        } else {
            problem(&key, &raw.raw())
        };
        warn(form, &field, &key, issue, &mut first)?;
        result.push(&Array::of2(&key.into(), &raw.0));
    }
    let bridge = shown("vlan_filtering");
    child(panel, "[data-name=bridge-vlan]")?
        .class_list()
        .toggle_with_force("hidden", !bridge)?;
    if bridge {
        let data = vlans::collect(panel, &mut first)?;
        result.push(&Array::of2(&"_vlans".into(), &data));
    }
    tabs(panel)?;
    // The theme draws the count only on inactive tabs. Hidden fields
    // can still own an earlier badge, but never constrain this edit.
    widgets::sync_errors(form, panel)?;
    if let Some(message) = first {
        if submitting {
            form.error(&message)?;
        }
        return Ok(None);
    }
    Ok(Some(Object::from_entries(&result)?.into()))
}
