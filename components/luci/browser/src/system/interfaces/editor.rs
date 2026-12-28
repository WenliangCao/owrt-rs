//! Dialog lifetime is shorter than its page. All handlers are delegated
//! once, including custom controls rendered by a later protocol change.
mod device;
mod pools;
mod vlans;
use super::{
    Editor, Value, attr, changes, child, choices, dialog, items, listen, target, value, widgets,
};
use crate::check::interfaces::{active, list_address, prefix, problem, subnet};
use js_sys::Array;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, KeyboardEvent};

fn preview(panel: &Element) -> Result<(), JsValue> {
    let Some(cell) = panel.query_selector("[data-name=ipaddr]")? else {
        return Ok(());
    };
    let (ips, mask) = if let Some(list) = cell.query_selector(".cbi-dynlist")? {
        (widgets::entries(&list)?, String::new())
    } else {
        (
            vec![value(&child(&cell, "input")?)?],
            value(&child(panel, "[data-name=netmask] .cbi-dropdown")?)?,
        )
    };
    let ips = ips.iter().map(String::as_str).collect::<Vec<_>>();
    let info = subnet(&ips, &mask);
    for hint in items(panel, "[data-pool] [data-name=netmask] input")? {
        hint.set_attribute("placeholder", info.mask.as_deref().unwrap_or_default())?;
    }
    let broadcast = child(panel, "[data-name=broadcast] input")?;
    if let Some(v) = info.broadcast {
        broadcast.set_attribute("placeholder", &v.to_string())
    } else {
        broadcast.remove_attribute("placeholder")
    }
}

fn convert(panel: &Element, button: &Element) -> Result<(), JsValue> {
    let cell = child(panel, "[data-name=ipaddr] .cbi-value-field")?;
    let raw = value(&child(&cell, "input")?)?;
    let mask = child(panel, "[data-name=netmask]")?;
    let bits = value(&child(&mask, ".cbi-dropdown")?)?;
    let length = if bits.is_empty() {
        32
    } else if let Some(length) = prefix(&bits) {
        length
    } else {
        return Ok(());
    };
    let cidr = format!("{raw}/{length}");
    if !raw.is_empty() && (!list_address(&cidr) || crate::check::ipv4(&raw).is_none()) {
        return Ok(());
    }
    let content = child(&cell, "template")?.inner_html();
    if content.is_empty() || button.has_attribute("disabled") {
        return Ok(());
    }
    cell.set_inner_html(&content);
    mask.remove();
    if !raw.is_empty() {
        widgets::append(&child(&cell, ".cbi-dynlist")?, &cidr, &cidr, false)?;
    }
    preview(panel)
}

fn fields(panel: &Element) -> Result<Vec<Element>, JsValue> {
    items(
        panel,
        ".cbi-value[data-name]:not([data-name='_ifacestat_modal'],[data-name='_switch_proto'],[data-name='_dhcp'],[data-pool] *)",
    )
}

fn read(field: &Element) -> Result<Value, JsValue> {
    if field.query_selector(".cbi-dynlist")?.is_none()
        && let Some(menu) = field.query_selector(".cbi-dropdown")?
    {
        return choices::read(&menu).map(Value);
    }
    widgets::field_value(field).map(Value)
}

fn warn(
    form: &Editor,
    field: &Element,
    key: &str,
    issue: Option<&str>,
    first: &mut Option<String>,
) -> Result<(), JsValue> {
    let input = child(field, ".cbi-dropdown,input:not([type=hidden]),select")?;
    input
        .class_list()
        .toggle_with_force("cbi-input-invalid", issue.is_some())?;
    if let Some(issue) = issue {
        let label = child(field, "label")?.text_content().unwrap_or_default();
        let problem = form.tr(issue).replace(
            "%d",
            match key {
                "mtu" => "9200",
                "ip6assign" => "128",
                _ => "1",
            },
        );
        let message = if issue.starts_with("Invalid ")
            || issue.starts_with("The ")
            || issue.starts_with("Expecting")
        {
            problem
        } else {
            form.tr("Expecting: %s").replace("%s", &problem)
        };
        input.set_attribute("data-tooltip", &message)?;
        input.set_attribute("data-tooltip-style", "error")?;
        first.get_or_insert_with(|| {
            format!(
                "{} {message}",
                form.tr("Option \"%s\" contains an invalid input value.")
                    .replace("%s", &label)
            )
        });
    } else {
        input.remove_attribute("data-tooltip-style")?;
        input.remove_attribute("data-tooltip")?;
    }

    Ok(())
}

// Two nested tabsets may both contain "general" and "ipv6".
fn select(menu: &Element, tab: &str) -> Result<(), JsValue> {
    let body = menu.next_element_sibling().ok_or(JsValue::NULL)?;
    crate::tabs::select_pairs(
        menu.query_selector_all(":scope > li[data-tab]")?,
        body.query_selector_all(":scope > div[data-tab]")?,
        tab,
        false,
    )
}

fn tabs(panel: &Element) -> Result<(), JsValue> {
    for menu in items(panel, ".cbi-tabmenu")? {
        let group = menu.next_element_sibling().ok_or(JsValue::NULL)?;
        let mut first = None;
        let mut selected = false;
        for tab in items(&menu, ":scope > li[data-tab]")? {
            let name = attr(&tab, "data-tab")?;
            let visible = group
                .query_selector(&format!(
                    ":scope > div[data-tab='{name}'] > .cbi-value:not(.hidden)"
                ))?
                .is_some();
            tab.unchecked_ref::<web_sys::HtmlElement>()
                .style()
                .set_property("display", if visible { "" } else { "none" })?;
            if visible {
                selected |= tab.class_list().contains("cbi-tab");
                first.get_or_insert(name);
            }
        }
        if !selected && let Some(name) = first {
            select(&menu, &name)?;
        }
    }
    Ok(())
}

fn validate(form: &Editor, panel: &Element, submitting: bool) -> Result<Option<JsValue>, JsValue> {
    if attr(panel, "data-kind")? == "device" {
        return device::validate(form, panel, submitting);
    }
    let original = attr(panel, "data-proto")?;
    let options = fields(panel)?;
    let mut fields = std::collections::BTreeMap::new();
    for field in &options {
        fields.insert(attr(field, "data-name")?, read(field)?);
    }
    let value = |key: &str| fields.get(key).map(Value::raw);
    let scalar = fields
        .iter()
        .map(|(k, v)| (k.as_str(), v.raw()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let visible = |key: &str| active(&original, key, |k| scalar.get(k).map(String::as_str));
    if let Some(switch) = panel.query_selector("[data-name=_switch_proto]")? {
        switch
            .class_list()
            .toggle_with_force("hidden", !visible("_switch_proto"))?;
    }
    let mut first = None;
    let result = Array::new();
    for field in options {
        let key = attr(&field, "data-name")?;
        let shown = visible(&key);
        field.class_list().toggle_with_force("hidden", !shown)?;
        if !shown {
            continue;
        }
        let current = fields.get(&key).ok_or(JsValue::NULL)?;
        let syntax = if key == "ipaddr" && current.is_list() {
            "cidr"
        } else {
            &key
        };
        let mut issue = if current.is_list() {
            current.items().find_map(|v| problem(syntax, &v.raw()))
        } else if key == "broadcast" && original == "dhcp" {
            None
        } else {
            problem(syntax, &current.raw())
        };
        if key == "gateway"
            && !current.raw().is_empty()
            && let Some(local) = fields.get("ipaddr")
        {
            let address = current.raw();
            if local
                .items()
                .any(|ip| ip.raw().split('/').next() == Some(&address))
                || local.raw() == address
            {
                issue = Some("The gateway address must not be a local IP address");
            }
        }
        if key == "name" {
            let id = value("name").unwrap_or_default();
            if id == "loopback"
                || items(&form.view, "tr[data-sid]")?
                    .iter()
                    .any(|el| el.get_attribute("data-sid").as_deref() == Some(&id))
            {
                issue = Some("The interface name is already used");
            }
            if !submitting && id.is_empty() {
                issue = None;
            }
        }
        warn(form, &field, &key, issue, &mut first)?;
        result.push(&Array::of2(&key.into(), &current.0));
    }
    if let Some(dhcp) = panel.query_selector("[data-name=_dhcp]")? {
        let data = pools::collect(form, &dhcp, &original, &mut first)?;
        result.push(&Array::of2(&"_dhcp".into(), &data));
    }
    tabs(panel)?;
    preview(panel)?;
    if let Some(message) = first {
        if submitting {
            form.error(&message)?;
        }
        return Ok(None);
    }
    Ok(Some(js_sys::Object::from_entries(&result)?.into()))
}

// A successful save replaces the table. Resolve the action in the new
// document fragment instead of retaining a reference to the removed row.
fn focus_opener(view: &Element, panel: &Element) -> Result<(), JsValue> {
    let id = attr(panel, "data-edit")?;
    let kind = attr(panel, "data-kind")?;
    let (edit, add) = if kind == "device" {
        ("device-edit", "device-add")
    } else {
        ("interface-edit", "interface-add")
    };
    if !id.is_empty() && kind != "new" {
        for button in items(view, &format!("button[data-action={edit}]"))? {
            if let Some(row) = button.closest("tr[data-sid]")?
                && attr(&row, "data-sid")? == id
            {
                return button.unchecked_ref::<HtmlElement>().focus();
            }
        }
    }
    child(view, &format!("button[data-action={add}]"))?
        .unchecked_ref::<HtmlElement>()
        .focus()
}

fn save(form: &Editor, panel: &Element, button: &Element, op: &str) -> Result<(), JsValue> {
    let Some(data) = validate(form, panel, true)? else {
        return Ok(());
    };
    let id = attr(panel, "data-edit")?;
    let kind = if op == "create-pool" {
        "pool".to_string()
    } else {
        attr(panel, "data-kind")?
    };
    let reopen = match op {
        "switch" | "create-pool" => Some(id.clone()),
        "create" => Some(Value(data.clone()).get("name").raw()),
        _ => None,
    };
    let command = dialog::encode(&Array::of3(&kind.into(), &id.into(), &data))?;
    let before = attr(&form.view, "data-before")?;
    let editor = form.clone();
    let panel = panel.clone();
    form.request(
        button,
        &format!("before={before}&command={command}"),
        move |reply| {
            changes::close(&panel.parent_element().ok_or(JsValue::NULL)?)?;
            panel.remove();
            super::refresh(&editor.view, &reply, None)?;
            if let Some(name) = reopen {
                for row in items(&editor.view, "#cbi-network-interface tr[data-sid]")? {
                    if attr(&row, "data-sid")? == name {
                        return open(&editor, &child(&row, ".cbi-button-edit")?, "interface-edit");
                    }
                }
                return Err(JsValue::NULL);
            }
            let _ = focus_opener(&editor.view, &panel);
            Ok(())
        },
    )
}
fn show(editor: &Editor, body: &str) -> Result<(), JsValue> {
    let view = &editor.view;
    let doc = view.owner_document().ok_or(JsValue::NULL)?;
    let overlay = changes::overlay(&doc)?;
    if let Some(old) = overlay.query_selector(".interface-modal")? {
        old.remove();
    }
    overlay.insert_adjacent_html("beforeend", body)?;
    let modal = child(&overlay, ".interface-modal")?;
    let title = child(&modal, "h4")?;
    title.set_id("network-edit-title");
    modal.set_attribute("aria-labelledby", &title.id())?;
    child(&modal, "button[data-op=dismiss]")?.set_attribute("data-dismiss-on-escape", "")?;
    choices::initialize(&modal)?;
    if attr(&modal, "data-kind")? == "device" {
        vlans::initialize(&modal)?;
    } else {
        let proto = value(&child(&modal, "[data-name=proto] select")?)?;
        modal.set_attribute("data-proto", &proto)?;
    }
    validate(editor, &modal, false)?;
    changes::present(&overlay, ".interface-modal")?;
    let first = if attr(&modal, "data-kind")? == "new" {
        child(&modal, "[data-name=name] input")?
    } else {
        title.set_attribute("tabindex", "-1")?;
        title
    };
    let _ = first.unchecked_ref::<HtmlElement>().focus();
    Ok(())
}

pub(super) fn open(editor: &Editor, button: &Element, kind: &str) -> Result<(), JsValue> {
    let id = button
        .closest("[data-sid]")?
        .and_then(|r| r.get_attribute("data-sid"))
        .unwrap_or_default();
    let request = dialog::encode(&Array::of2(&kind.into(), &id.into()))?;
    let owner = editor.clone();
    let before = attr(&editor.view, "data-before")?;
    editor.request(
        button,
        &format!("before={before}&inspect={request}"),
        move |body| show(&owner, &body),
    )
}

fn clicked(form: &Editor, panel: &Element, el: &Element) -> Result<(), JsValue> {
    if el.closest("[disabled]")?.is_some() || form.view.has_attribute("data-pending") {
        return Ok(());
    }
    if let Some(menu) = panel.query_selector(".cbi-dropdown[open]")?
        && !menu.contains(Some(el))
    {
        changes::fold(&menu)?
    }
    if let Some(tab) = el.closest(".cbi-tabmenu li[data-tab]")? {
        select(
            &tab.parent_element().ok_or(JsValue::NULL)?,
            &attr(&tab, "data-tab")?,
        )?;
        return vlans::measure(panel);
    }
    if vlans::click(panel, el, &el.get_attribute("data-op").unwrap_or_default())? {
        return validate(form, panel, false).map(drop);
    }
    if let Some(op) = el.get_attribute("data-op") {
        match op.as_str() {
            "save" | "switch" | "create" | "create-pool" => return save(form, panel, el, &op),
            "cidr" => return convert(panel, el),
            "dismiss" => {
                changes::close(&panel.parent_element().ok_or(JsValue::NULL)?)?;
                panel.remove();
                return focus_opener(&form.view, panel);
            }
            "show-password" => {
                let input = el.previous_element_sibling().ok_or(JsValue::NULL)?;
                let next = if attr(&input, "type")? == "password" {
                    "text"
                } else {
                    "password"
                };
                return input.set_attribute("type", next);
            }
            _ => {}
        }
    }
    if !widgets::click_list(form, el)?
        && let Some(menu) = el.closest(".cbi-dropdown")?
    {
        choices::click(&menu, el)?;
    }
    validate(form, panel, false).map(drop)
}

pub(super) fn attach(owner: &Rc<Editor>) -> Result<(), JsValue> {
    let doc = owner.view.owner_document().ok_or(JsValue::NULL)?;
    let form = owner.clone();
    let body = doc.body().ok_or(JsValue::NULL)?;
    widgets::lists(&body)?;
    listen(&doc, "click", move |ev| {
        if let Some(el) = target(&ev)
            && let Ok(Some(modal)) = el.closest(".interface-modal")
        {
            if el.closest(".cbi-tabmenu").ok().flatten().is_some() {
                ev.prevent_default();
            }
            let _ = clicked(&form, &modal, &el);
        }
    })?;
    let form = owner.clone();
    listen(&doc, "keydown", move |ev| {
        if let Some(el) = target(&ev)
            && let Some(key) = ev.dyn_ref::<KeyboardEvent>()
            && let Ok(Some(modal)) = el.closest(".interface-modal")
        {
            if key.default_prevented()
                || el
                    .closest("[disabled],[aria-disabled=true]")
                    .ok()
                    .flatten()
                    .is_some()
            {
                return;
            }
            if key.key() == "Enter"
                && el.class_list().contains("create-item-input")
                && let Ok(Some(menu)) = el.closest(".cbi-dropdown")
            {
                ev.prevent_default();
                if menu.closest(".cbi-dynlist").ok().flatten().is_some() {
                    let _ = widgets::custom_choice(&el);
                } else {
                    let _ = choices::create(&menu, &el);
                }
            } else if matches!(key.key().as_str(), "Enter" | " ")
                && el
                    .closest(".cbi-dropdown[open] li[data-value]")
                    .ok()
                    .flatten()
                    .is_some()
            {
                ev.prevent_default();
                let _ = clicked(&form, &modal, &el);
            } else {
                let _ = widgets::keyboard(&form, key, &el);
            }
            let _ = validate(&form, &modal, false);
        }
    })?;
    for event in ["input", "change", "focusout"] {
        let form = owner.clone();
        listen(&doc, event, move |ev| {
            if let Some(el) = target(&ev)
                && let Ok(Some(modal)) = el.closest(".interface-modal")
            {
                if event == "input" {
                    let _ = el.set_attribute("data-edited", "");
                }
                let _ = validate(&form, &modal, false);
            }
        })?;
    }
    Ok(())
}
