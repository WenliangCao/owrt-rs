//! A click arms a single attempt at the next refresh. A transport
//! failure is *not* permission to replay ifup or ifdown. The next tick
//! observes current state, never infers success from command delivery.
use super::{Editor, Poll, Value, attr, changes, child, dialog, items, poll_text};
use crate::{html::escape, post, status};
use js_sys::{Array, JSON};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement};

fn buttons(row: &Element, lock: bool) -> Result<(), JsValue> {
    for b in items(row, ".reconnect,.down")? {
        if lock {
            if !b.has_attribute("disabled") {
                b.set_attribute("data-armed", "")?;
            }
            b.set_attribute("disabled", "")?;
        } else {
            if b.has_attribute("data-armed") {
                b.remove_attribute("disabled")?;
                b.remove_attribute("data-armed")?;
            }
            b.class_list().remove_1("spinning")?;
        }
    }
    Ok(())
}

fn describe(row: &Element, label: &str) -> Result<(), JsValue> {
    child(row, "[data-name=_ifacestat] > div")?
        .set_inner_html(&format!("<em>{}</em>", escape(label)));
    Ok(())
}

fn queue(form: &Editor, row: &Element, op: &str) -> Result<(), JsValue> {
    let label = if op == "stop" {
        "Interface is shutting down..."
    } else {
        "Interface is reconnecting..."
    };
    row.set_attribute("data-next", op)?;
    describe(row, &form.tr(label))
}

const PROMPT: &str = r#"You appear to be currently connected to the device via the "%h" interface. Do you really want to shut down the interface?"#;

fn confirm(form: &Editor, id: &str) -> Result<(), JsValue> {
    let doc = form.view.owner_document().ok_or(JsValue::NULL)?;
    let overlay = changes::overlay(&doc)?;
    let box_ = doc.create_element("div")?;
    box_.set_class_name("modal confirm-stop");
    box_.set_attribute("role", "dialog")?;
    box_.set_attribute("aria-modal", "true")?;
    box_.set_attribute("data-iface", id)?;
    let tr = |key: &str| escape(&form.tr(key));
    box_.set_attribute("aria-labelledby", "network-stop-title")?;
    box_.set_inner_html(&format!(r#"<h4 id="network-stop-title">{}</h4><p>{}</p><div class="button-row"><button class="btn cbi-button cbi-button-neutral" data-stop="cancel" data-dismiss-on-escape>{}</button> <button class="btn cbi-button cbi-button-negative important" data-stop="yes">{}</button></div>"#,
        tr("Confirm disconnect"),tr(PROMPT).replace("%h",&escape(id)),tr("Cancel"),tr("Disconnect")));
    overlay.append_child(&box_)?;
    changes::present(&overlay, ".confirm-stop")?;
    child(&box_, "[data-stop=cancel]")?
        .unchecked_ref::<HtmlElement>()
        .focus()
}

pub(super) fn decide(form: &Editor, button: &Element) -> Result<(), JsValue> {
    let panel = button.closest(".confirm-stop")?.ok_or(JsValue::NULL)?;
    let name = attr(&panel, "data-iface")?;
    changes::close(&panel.parent_element().ok_or(JsValue::NULL)?)?;
    panel.remove();
    form.view.remove_attribute("data-checking")?;
    for row in items(&form.view, "#cbi-network-interface tr[data-sid]")? {
        if attr(&row, "data-sid")? == name {
            return if attr(button, "data-stop")? == "yes" {
                queue(form, &row, "stop")
            } else {
                buttons(&row, false)?;
                child(&row, ".down")?.unchecked_ref::<HtmlElement>().focus()
            };
        }
    }
    Err(JsValue::NULL)
}

pub(super) fn arm(form: &Editor, button: &Element, op: &str) -> Result<(), JsValue> {
    let row = button.closest("tr")?.ok_or(JsValue::NULL)?;
    let name = attr(&row, "data-sid")?;
    let token = attr(&form.view, "data-token")?;
    let _ = button.dyn_ref::<HtmlElement>().map(HtmlElement::blur);
    button.class_list().add_1("spinning")?;
    buttons(&row, true)?;
    if op == "restart" {
        return queue(form, &row, op);
    }
    form.view.set_attribute("data-checking", "")?;
    let owner = form.clone();
    let pending = row.clone();
    let result = changes::inlet(&token, move |names| {
        if names.is_some_and(|names| !names.contains(&name)) {
            let _ = owner.view.remove_attribute("data-checking");
            let _ = queue(&owner, &pending, "stop");
        } else if confirm(&owner, &name).is_err() {
            let _ = owner.view.remove_attribute("data-checking");
            let _ = buttons(&pending, false);
        }
    });
    if result.is_err() {
        form.view.remove_attribute("data-checking")?;
        buttons(&row, false)?;
    }
    result
}

fn update(view: &Element, body: &str) -> Result<(), JsValue> {
    let states = Value(JSON::parse(body)?);
    for row in items(view, "#cbi-network-interface tr[data-sid]")? {
        let id = attr(&row, "data-sid")?;
        let current = states.get(&id);
        if !current.is_map() {
            continue;
        }
        if let Some(box_) = current.get("summary").0.as_string() {
            let holder = view
                .owner_document()
                .ok_or(JsValue::NULL)?
                .create_element("div")?;
            holder.set_inner_html(&box_);
            let body = child(&holder, ".ifacebox-body")?;
            child(&row, ".ifacebox-body")?.replace_with_with_node_1(&body)?;
        }
        if let Some(modal) = view
            .owner_document()
            .and_then(|d| d.get_element_by_id(&format!("{id}-ifc-status")))
            && let Some(html) = current.get("modal").0.as_string()
        {
            modal.set_inner_html(&html);
        }
        if row.has_attribute("data-next") || view.has_attribute("data-checking") {
            continue;
        }
        if !row.has_attribute("data-edited")
            && let Some(info) = current.get("info").0.as_string()
        {
            child(&row, "[data-name=_ifacestat] > div")?.set_inner_html(&info);
        }
        buttons(&row, false)?;
        for (selector, op) in [(".reconnect", "restart"), (".down", "stop")] {
            dialog::set(
                &child(&row, selector)?,
                "disabled",
                &(!current.get(op).truthy()).into(),
            )?;
        }
    }
    Ok(())
}

pub(super) fn tick(form: &Editor, poll: &Rc<Poll>, path: &str) -> Result<(), JsValue> {
    let view = &form.view;
    if view.has_attribute("data-pending") || status::applying(view) {
        return Ok(());
    }
    if let Some(row) = view.query_selector("tr[data-next]")? {
        let action = attr(&row, "data-next")?;
        let id = attr(&row, "data-sid")?;
        let command = dialog::encode(&Array::of2(&action.clone().into(), &id.into()))?;
        let body = format!(
            "token={}&before={}&command={command}",
            attr(view, "data-token")?,
            attr(view, "data-before")?
        );
        if !poll.request(false) {
            return Ok(());
        }
        row.remove_attribute("data-next")?;
        if action == "restart" {
            describe(&row, &form.tr("Interface is starting..."))?;
        }
        let lock = poll.clone();
        let owner = form.clone();
        let result = post(path, &body, 30000, move |code, _| {
            lock.finish();
            if code != 200 {
                let _ = owner.error(&format!("{} ({code})", owner.tr("Request failed")));
            }
        });
        if result.is_err() {
            poll.finish();
        }
        return result;
    }
    let current = view.clone();
    let revision = attr(view, "data-before")?;
    // Dismissing an editor hides the overlay without necessarily
    // detaching its DOM. A device editor has no live interface badge.
    let doc = view.owner_document().ok_or(JsValue::NULL)?;
    let open = doc.query_selector(".modal-overlay-active #modal_overlay .interface-modal[data-kind=interface]:not([hidden])")?.is_some();
    let query = if open { "live=1" } else { "live=1&modal=0" };
    poll_text(poll, view, &format!("{path}?{query}"), move |body| {
        if !current.has_attribute("data-pending")
            && current.get_attribute("data-before").as_deref() == Some(&revision)
        {
            let _ = update(&current, &body);
        }
    })
}
