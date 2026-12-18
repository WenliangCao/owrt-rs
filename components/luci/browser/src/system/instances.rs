//! Independent instance tab books over shared DNS and DHCP grids.
//! A modal stages only its row, not pending edits in the parent map.
use super::{
    Editor, attr, child, choices,
    dialog::set,
    grid, target, value,
    widgets::{self, checked, items},
};
use crate::{listen, tabs, value::Value};
use js_sys::{Array, JSON, Object};
use wasm_bindgen::JsValue;
use web_sys::Element;

fn show(scope: &Element, key: &str, visible: bool) -> Result<(), JsValue> {
    child(scope, &format!("[data-name={key}]"))?
        .class_list()
        .toggle_with_force("hidden", !visible)?;
    Ok(())
}

fn dependencies(scope: &Element) -> Result<(), JsValue> {
    match attr(scope, "data-kind")?.as_str() {
        "dnsmasq" if scope.query_selector("[data-name=logdhcp]")?.is_some() => {
            let on = |key| checked(&child(scope, &format!("[data-name={key}] input"))?);
            show(scope, "quietdhcp", !on("logdhcp")?)?;
            let active = on("enable_tftp")?;
            show(scope, "tftp_root", active)?;
            show(scope, "dhcp_boot", active)?;
        }
        "dnsmasq" => {
            let toggle = |key| checked(&child(scope, &format!("[data-name={key}] input"))?);
            let any = value(&child(scope, "[data-name=queryport] input")?)?.is_empty();
            show(scope, "minport", any)?;
            show(scope, "maxport", any)?;
            show(scope, "resolvfile", !toggle("noresolv")?)?;
            let on = toggle("rebind_protection")?;
            show(scope, "rebind_localhost", on)?;
            show(scope, "rebind_domain", on)?;
        }
        "dnsrr" => {
            let service = value(&child(scope, "[data-name=rrnumber] input")?)? == "65";
            for name in ["_svc_priority", "_svc_target", "_svc_params"] {
                show(scope, name, service)?;
            }
            show(scope, "_hexdata", !service)?;
        }
        _ => (),
    }
    Ok(())
}

pub(super) fn fill(panel: &Element, id: &str, values: &Value) -> Result<(), JsValue> {
    let node = child(panel, ".cbi-section-node")?;
    node.set_attribute("data-section-id", id)?;
    node.set_id(&format!("cbi-dhcp-{id}"));
    for field in items(panel, ".cbi-value")? {
        let key = attr(&field, "data-name")?;
        let name = format!("cbid.dhcp.{id}.{key}");
        field.set_attribute("data-field", &name)?;
        field.set_id(&format!("cbi-dhcp-{id}-{key}"));
        let widget = format!("widget.{name}");
        child(&field, "label")?.set_attribute("for", &widget)?;
        let v = values.get(&key);
        if let Some(list) = field.query_selector(".cbi-dynlist")? {
            list.set_id(&name);
            for entry in v.items() {
                widgets::append_choice(&list, &entry.raw(), false)?;
            }
            if let Some(input) = list.query_selector("input.cbi-input-text")? {
                input.set_id(&widget)
            }
        } else if let Some(menu) = field.query_selector(".cbi-dropdown")? {
            menu.set_id(&name);
            choices::fill(&menu, &v)?;
        } else if let Some(output) = field.query_selector("output")? {
            output.set_text_content(Some(&v.raw()));
            output.set_attribute("for", &name)?;
        } else {
            let input = child(&field, "input,select,textarea")?;
            input.set_id(&widget);
            if let Some(parent) = input.parent_element() {
                parent.set_id(&name)
            }
            let raw = v.raw();
            if input.get_attribute("type").as_deref() == Some("checkbox") {
                set(&input, "checked", &(raw == "1").into())?;
                if let Some(label) = field.query_selector(".cbi-checkbox label")? {
                    label.set_attribute("for", &widget)?;
                }
                continue;
            }
            if key != "table_family" || !raw.is_empty() {
                set(&input, "value", &raw.into())?
            }
        }
    }
    dependencies(panel)
}

fn extract(row: &Element, selector: &str) -> Result<JsValue, JsValue> {
    let fields = Array::new();
    for field in items(row, selector)? {
        let key = attr(&field, "data-name")?;
        if matches!(key.as_str(), "hexdata" | "_name") || field.class_list().contains("hidden") {
            continue;
        }
        let input = if let Some(menu) = field.query_selector(
            ".cbi-value-field > .cbi-dropdown,:scope > [data-field] > .cbi-dropdown",
        )? {
            choices::read(&menu)?
        } else {
            widgets::field_value(&field)?
        };
        fields.push(&Array::of2(&key.into(), &input));
    }
    Ok(Object::from_entries(&fields)?.into())
}

pub(super) fn read(editor: &Editor, panel: &Element) -> Result<Option<JsValue>, JsValue> {
    for input in items(panel, ".cbi-input-text, .cbi-value-field > .cbi-dropdown")? {
        if let Some(problem) = editor.mark(&input)? {
            editor.error(&problem)?;
            return Ok(None);
        }
    }
    let packed = extract(panel, ".cbi-value[data-name]")?;
    if editor.view.has_attribute("data-dhcp")
        && let Some(message) = super::dhcp::check_row(editor, panel, &Value(packed.clone()))?
    {
        editor.error(&message)?;
        return Ok(None);
    }
    Ok(Some(packed))
}

pub(super) fn inline(view: &Element, remove: Option<&str>) -> Result<JsValue, JsValue> {
    let rows = Array::new();
    let mut seen = std::collections::BTreeSet::new();
    for row in items(view, "[data-instance],[data-inline] tr[data-sid]")? {
        let id = attr(&row, "data-section-id")?;
        if remove == Some(&id) || !seen.insert(id.clone()) {
            continue;
        }
        let fields = if row.has_attribute("data-instance") {
            "[data-option]"
        } else {
            "td[data-name]"
        };
        rows.push(&Array::of2(&id.into(), &extract(&row, fields)?));
    }
    Ok(Object::from_entries(&rows)?.into())
}

fn select(book: &Element, chosen: Option<String>) -> Result<(), JsValue> {
    let storage = web_sys::window().and_then(|w| w.session_storage().ok().flatten());
    let area = if book.closest("[data-dhcp]")?.is_some() {
        "dhcp"
    } else {
        "dns"
    };
    let key = format!("luci-rs.tabs.{area}.{}", attr(book, "data-book")?);
    let initial = chosen.is_none();
    let requested = chosen.or_else(|| storage.as_ref()?.get_item(&key).ok().flatten());
    let mut current = attr(&child(book, "li[data-tab]")?, "data-tab")?;
    for tab in items(book, ":scope > li:not([style])")? {
        let name = attr(&tab, "data-tab")?;
        if Some(&name) == requested.as_ref() {
            current = name;
            break;
        }
    }
    let panes = book.next_element_sibling().ok_or(JsValue::NULL)?;
    tabs::select_pairs(
        book.query_selector_all(":scope > li[data-tab]")?,
        panes.query_selector_all(":scope > div[data-tab]")?,
        &current,
        initial,
    )?;
    if let Some(s) = storage {
        let _ = s.set_item(&key, &current);
    }
    for table in items(&panes, "table")? {
        // Repeatedly measuring an already constrained action cell
        // subtracts its horizontal padding on each tab change.
        if table
            .query_selector("th.cbi-section-actions[style]")?
            .is_none()
        {
            grid::measure(&table)?
        }
    }
    Ok(())
}

fn changed(editor: &Editor, input: &Element) -> Result<(), JsValue> {
    let view = &editor.view;
    if input.class_list().contains("cbi-section-create-name") {
        let name = value(input)?;
        let valid =
            !name.is_empty() && name.bytes().all(|c| c == b'_' || c.is_ascii_alphanumeric());
        let duplicate = valid
            && view
                .query_selector(&format!("[data-section-id='{name}']"))?
                .is_some();
        let parent = input.closest(".cbi-section-create")?.ok_or(JsValue::NULL)?;
        let button = child(&parent, "[data-new-instance],[data-new-tag]")?;
        let blocked = if input.has_attribute("data-tag") {
            Value(JSON::parse(&attr(view, "data-names")?)?)
                .items()
                .any(|v| v.raw() == name)
        } else {
            false
        };
        let duplicate = duplicate || blocked;
        set(
            &button,
            "disabled",
            &(!valid || duplicate || input.has_attribute("disabled")).into(),
        )?;
        let invalid = duplicate || !valid && !name.is_empty();
        input
            .class_list()
            .toggle_with_force("cbi-input-invalid", invalid)?;
        if invalid {
            let reason = if duplicate && input.has_attribute("data-tag") {
                format!(
                    "{} {}",
                    editor.tr("Name already exists."),
                    editor.tr("Choose a unique name.")
                )
            } else if duplicate {
                editor.tr("This section already exists")
            } else {
                editor
                    .tr("Expecting: %s")
                    .replace("%s", &editor.tr("valid UCI identifier"))
            };
            input.set_attribute("data-tooltip", &reason)?;
            input.set_attribute("data-tooltip-style", "error")?;
        } else {
            input.remove_attribute("data-tooltip")?;
            input.remove_attribute("data-tooltip-style")?;
        }
        return Ok(());
    }
    if let Some(group) = input.closest("[data-kind]")? {
        dependencies(&group)?;
    }
    if input.matches(".cbi-input-text,.create-item-input")? {
        editor.mark(input)?;
    }
    if view.has_attribute("data-dhcp") && input.closest("[data-instance]")?.is_some() {
        widgets::sync_errors(editor, view)?;
    }
    // Synchronize plain text cells in grids repeated by multiple instances.
    if let Some(field) = input.closest("[data-inline] [data-field]")? {
        if !input.matches(".cbi-input-text")? || field.closest(".cbi-dynlist")?.is_some() {
            return Ok(());
        }
        let id = attr(&field, "data-field")?;
        let text = value(input)?;
        for e in items(view, &format!("[data-inline] [data-field='{id}'] input"))? {
            if e != *input {
                set(&e, "value", &text.clone().into())?
            }
        }
    }
    Ok(())
}

pub(super) fn attach(editor: &Editor, panel: &Element) -> Result<(), JsValue> {
    let view = &editor.view;
    widgets::lists(view)?;
    for menu in items(view, "[data-choice]")? {
        choices::fill(&menu, &Value(JSON::parse(&attr(&menu, "data-choice")?)?))?;
    }
    if view.has_attribute("data-dhcp") {
        for input in items(
            view,
            "[data-inline] .cbi-dropdown,[data-inline] .cbi-input-text",
        )? {
            editor.mark(&input)?;
        }
    }
    for book in items(view, "ul[data-book]")? {
        select(&book, None)?;
    }
    listen(view, "click", move |ev| {
        if let Some(el) = target(&ev)
            && let Ok(Some(tab)) = el.closest("ul[data-book] > li")
            && let Some(book) = tab.parent_element()
        {
            ev.prevent_default();
            let _ = select(&book, tab.get_attribute("data-tab"));
        }
    })?;
    for root in [panel, view] {
        for event in ["input", "keyup", "change", "focusout"] {
            let form = editor.clone();
            listen(root, event, move |ev| {
                if let Some(input) = target(&ev) {
                    // A pasted replacement has not yet been validated on
                    // keydown. Rows use the previous verdict until keyup.
                    if event == "input" && input.closest(".cbi-dynlist").ok().flatten().is_some() {
                        return;
                    }
                    let _ = changed(&form, &input);
                }
            })?;
        }
    }
    Ok(())
}
