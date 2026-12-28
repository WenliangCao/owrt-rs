//! The overview owns one poll timer. A pending command is consumed
//! before sending. A scan may update only the panel which started it.
mod edit;
mod qr;
mod scan;
use super::{
    Action, Editor, Poll, Value, attr, changes, child, choices, dialog, grid, listen, poll_text,
    target, update_form, value,
    widgets::{self, items},
};
use crate::{check::wireless, status};
use js_sys::{Array, JSON};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, KeyboardEvent, Window};

fn measure(view: &Element) -> Result<(), JsValue> {
    for table in items(view, "table.cbi-section-table")? {
        grid::measure(&table)?
    }
    crate::sort::restore(view)?;
    stations(view, None)
}

// Only the body of the station table is replaced by the five-second poll.
// Retain a valid selection and never copy addresses or session data into it.
fn stations(view: &Element, requested: Option<&str>) -> Result<(), JsValue> {
    let Some(menu) = view.query_selector("#station-filters")? else {
        return Ok(());
    };
    let rows = items(view, "#wifi_assoclist_table tr[data-station]")?;
    let mut selected = String::from("all");
    let controls = items(&menu, "button[data-station-filter]")?;
    let mut choices = 0;
    for control in &controls {
        let key = attr(control, "data-station-filter")?;
        let count = if key == "all" {
            rows.len()
        } else {
            view.query_selector_all(&format!(
                r#"#wifi_assoclist_table tr[data-station~="{key}"]"#
            ))?
            .length() as usize
        };
        if count == 0
            && !(key == "weak"
                && view
                    .query_selector(r#"tr[data-station~="sampled"]"#)?
                    .is_some())
        {
            control.set_attribute("hidden", "")?;
            continue;
        }
        choices += 1;
        control.remove_attribute("hidden")?;
        child(control, "span")?.set_text_content(Some(&count.to_string()));
        if requested.map_or_else(
            || control.get_attribute("aria-pressed").as_deref() == Some("true"),
            |v| v == key,
        ) {
            selected = key;
        }
    }
    if choices > 1 {
        menu.remove_attribute("hidden")?
    } else {
        menu.set_attribute("hidden", "")?
    }
    for control in controls {
        control.set_attribute(
            "aria-pressed",
            if attr(&control, "data-station-filter")? == selected {
                "true"
            } else {
                "false"
            },
        )?;
    }
    let mut any = false;
    for row in rows {
        if selected == "all"
            || attr(&row, "data-station")?
                .split_ascii_whitespace()
                .any(|v| v == selected)
        {
            row.remove_attribute("hidden")?;
            any = true;
        } else {
            row.set_attribute("hidden", "")?
        }
    }
    let empty = child(view, "#station-empty")?;
    if any || selected == "all" {
        empty.set_attribute("hidden", "")
    } else {
        empty.remove_attribute("hidden")
    }
}

fn show(owner: &Editor, body: &str) -> Result<Element, JsValue> {
    let doc = owner.view.owner_document().ok_or(JsValue::NULL)?;
    let overlay = changes::overlay(&doc)?;
    let temp = doc.create_element("div")?;
    temp.set_inner_html(body);
    let panel = child(&temp, ".modal")?;
    for old in items(&overlay, "[data-wireless-panel]")? {
        old.remove()
    }
    panel.set_attribute("data-wireless-panel", "")?;
    if let Some(button) = panel.query_selector("button[data-op=dismiss]")? {
        button.set_attribute("data-dismiss-on-escape", "")?;
    }
    overlay.append_child(&panel)?;
    changes::present(&overlay, "[data-wireless-panel]")?;
    choices::initialize(&panel)?;
    Ok(panel)
}

fn dismiss(panel: &Element) -> Result<(), JsValue> {
    changes::close(&panel.parent_element().ok_or(JsValue::NULL)?)?;
    panel.remove();
    Ok(())
}

fn inspect(owner: &Editor, button: &Element, payload: &Array) -> Result<(), JsValue> {
    let before = attr(&owner.view, "data-before")?;
    let encoded = dialog::encode(payload)?;
    let form = owner.clone();
    let joining = payload.get(2);
    owner.request(
        button,
        &format!("before={before}&inspect={encoded}"),
        move |body| {
            let panel = show(&form, &body)?;
            if joining.is_undefined() {
                edit::initialize(&form, &panel)
            } else {
                scan::initialize(&form, &panel, joining)
            }
        },
    )
}

fn send(
    owner: &Editor,
    button: &Element,
    payload: &Array,
    apply: Option<Action>,
) -> Result<(), JsValue> {
    let before = attr(&owner.view, "data-before")?;
    let action = payload.get(0).as_string().ok_or(JsValue::NULL)?;
    let command = dialog::encode(payload)?;
    let panel = button.closest("[data-wireless-panel]")?;
    let form = owner.clone();
    let control = button.clone();
    // A successful link operation need not change the UCI revision. Don't
    // let a late observation from before that operation own the controls.
    let serial = owner
        .view
        .get_attribute("data-round")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or_default();
    owner
        .view
        .set_attribute("data-round", &serial.wrapping_add(1).to_string())?;
    owner.request(
        button,
        &format!("before={before}&command={command}"),
        move |body| {
            if matches!(action.as_str(), "restart" | "disconnect") {
                if !body.is_empty() {
                    return Err(JsValue::NULL);
                }
                control.set_attribute("disabled", "")?;
                control.class_list().add_1("spinning")?;
                return Ok(());
            }
            let mut next = None;
            if let Some(panel) = panel {
                if action == "join" {
                    next = Some(attr(&panel, "data-next")?)
                }
                dismiss(&panel)?;
            }
            if update_form(&form.view, "#view[data-wireless]", &body, apply)? {
                measure(&form.view)?;
                if let Some(next) = next {
                    for row in items(&form.view, "tr[data-sid]")? {
                        if attr(&row, "data-sid")? == next {
                            return inspect(
                                &form,
                                &child(&row, "button[data-op=edit]")?,
                                &Array::of2(&"edit".into(), &next.into()),
                            );
                        }
                    }
                    return Err(JsValue::NULL);
                }
            }
            Ok(())
        },
    )
}

pub(super) fn save(
    editor: &Editor,
    button: &Element,
    apply: Option<Action>,
) -> Result<(), JsValue> {
    send(editor, button, &Array::of1(&"save".into()), apply)
}

fn refresh(view: &Element, body: &str) -> Result<(), JsValue> {
    if view.has_attribute("data-pending") {
        return Ok(());
    }
    let data = Value(JSON::parse(body)?);
    let rows = data.get("rows");
    if !rows.is_map() || !data.get("table").0.is_string() {
        return Err(JsValue::NULL);
    }
    if let Some(summary) = data.get("summary").0.as_string() {
        let metrics = child(view, "#radio-metrics")?;
        if metrics.inner_html() != summary {
            metrics.set_inner_html(&summary);
        }
    }
    for row in items(view, "tr[data-sid]")? {
        let item = rows.get(&attr(&row, "data-sid")?);
        if !item.get("badge").0.is_string() || !item.get("info").0.is_string() {
            continue;
        }
        child(&row, "[data-name=_badge] > div")?.set_inner_html(&item.get("badge").raw());
        if !row.has_attribute("data-edited") && !row.has_attribute("data-queued") {
            child(&row, "[data-name=_stat]")?.set_inner_html(&item.get("info").raw());
            if let Some(restart) = row.query_selector("button[data-op=restart].spinning")? {
                restart.class_list().remove_1("spinning")?;
                restart.remove_attribute("disabled")?;
            }
        }
    }
    child(view, "#wifi_assoclist_table")?.set_inner_html(&data.get("table").raw());
    crate::sort::restore(view)?;
    stations(view, None)?;
    let doc = view.owner_document().ok_or(JsValue::NULL)?;
    if let Some(badge) = doc.query_selector(".wireless-edit [data-network]")? {
        let value = rows.get(&attr(&badge, "data-network")?).get("dialog");
        if value.0.is_string() {
            badge.set_outer_html(&value.raw())
        }
    }
    Ok(())
}

fn tick(owner: &Editor, poll: &Rc<Poll>, path: &str) -> Result<(), JsValue> {
    if owner.view.has_attribute("data-pending") || status::applying(&owner.view) {
        return Ok(());
    }
    let doc = owner.view.owner_document().ok_or(JsValue::NULL)?;
    if let Some(row) = owner.view.query_selector("tr[data-queued]")? {
        row.remove_attribute("data-queued")?;
        let button = child(&row, "button[data-op=restart]")?;
        return send(
            owner,
            &button,
            &Array::of2(&"restart".into(), &attr(&row, "data-sid")?.into()),
            None,
        );
    }
    if let Some(panel) = doc.query_selector(".wireless-scan")? {
        scan::refresh(owner, &panel, path)?
    }
    let view = owner.view.clone();
    let serial = view.get_attribute("data-round");
    poll_text(poll, &owner.view, &format!("{path}?live=1"), move |reply| {
        if view.get_attribute("data-round") == serial {
            let _ = refresh(&view, &reply);
        }
    })
}

fn handle(owner: &Editor, button: &Element, op: &str) -> Result<(), JsValue> {
    if let Some(panel) = button.closest("[data-wireless-panel]")? {
        return match op {
            "dismiss" => {
                dismiss(&panel)?;
                if let Some(opener) = owner.view.query_selector("[data-radio-opener]")? {
                    opener.remove_attribute("data-radio-opener")?;
                    opener.dyn_into::<HtmlElement>()?.focus()?;
                }
                Ok(())
            }
            "pause" => scan::pause(owner, button),
            "join" => scan::join(owner, &panel, button),
            "submit" => scan::submit(owner, &panel, button),
            "show-password" => reveal(button),
            "qr" => qr::open(&panel),
            "qr-back" => qr::back(&panel),
            "qr-copy" => qr::select(button),
            _ => edit::action(owner, &panel, button, op),
        };
    }
    // Continue is an explicit apply action. Like the network switches,
    // the installed migration handler calls apply() with no checked flag.
    if op == "migrate" {
        return send(
            owner,
            button,
            &Array::of1(&op.into()),
            Some(Action::Unchecked),
        );
    }
    if op == "disconnect" {
        let command = Array::of3(
            &op.into(),
            &attr(button, "data-sid")?.into(),
            &attr(button, "data-address")?.into(),
        );
        return send(owner, button, &command, None);
    }
    let row = button.closest("tr[data-sid]")?.ok_or(JsValue::NULL)?;
    let id = attr(&row, "data-sid")?;
    if matches!(op, "edit" | "add" | "scan") {
        if let Some(previous) = owner.view.query_selector("[data-radio-opener]")? {
            previous.remove_attribute("data-radio-opener")?;
        }
        button.set_attribute("data-radio-opener", "")?;
    }
    let command = Array::of2(&op.into(), &id.clone().into());
    match op {
        "scan" => scan::open(owner, &id),
        "edit" | "add" => inspect(owner, button, &command),
        // LuCI's network_updown calls apply() without a checked flag.
        // This button is not the separate Save & Apply dropdown.
        "toggle" => send(owner, button, &command, Some(Action::Unchecked)),
        "remove" => send(owner, button, &command, None),
        "restart" => {
            row.set_attribute("data-queued", "")?;
            let desc = child(&row, "[data-name=_stat] > div")?;
            desc.set_inner_html("<em></em>");
            child(&desc, "em")?.set_text_content(Some(&owner.tr("Device is restarting…")));
            button.set_attribute("disabled", "")?;
            button.class_list().add_1("spinning")?;
            button.unchecked_ref::<HtmlElement>().blur()
        }
        _ => Ok(()),
    }
}

fn reveal(button: &Element) -> Result<(), JsValue> {
    let input = child(&button.parent_element().ok_or(JsValue::NULL)?, "input")?;
    let hide = input.get_attribute("type").as_deref() == Some("text");
    input.set_attribute("type", if hide { "password" } else { "text" })
}

fn clicked(owner: &Editor, el: &Element) -> Result<(), JsValue> {
    if owner.view.has_attribute("data-pending")
        || el.closest("[disabled],[aria-disabled=true]")?.is_some()
    {
        return Ok(());
    }
    if let Some(header) = el.closest(
        ".wireless-scan th[data-sortable-row],#wifi_assoclist_table th[data-sortable-row]",
    )? {
        return crate::sort::clicked(&header);
    }
    if let Some(panel) = el.closest("[data-wireless-panel]")? {
        if let Some(menu) = panel.query_selector(".cbi-dropdown[open]")?
            && !menu.contains(Some(el))
        {
            changes::fold(&menu)?
        }
        if widgets::click_list(owner, el)? {
            return update(owner, &panel);
        }
        if let Some(menu) = el.closest(".cbi-dropdown")? {
            choices::click(&menu, el)?;
            return update(owner, &panel);
        }
        if el.closest(".cbi-tabmenu")?.is_some() {
            return edit::tab(&panel, el);
        }
        if let Some(action) = el.closest("[data-op]")? {
            return handle(owner, &action, &attr(&action, "data-op")?);
        }
        return edit::clicked(owner, &panel, el);
    }
    if !owner.view.contains(Some(el)) && el.closest(".wireless-migration")?.is_none() {
        return Ok(());
    }
    if let Some(button) = el.closest("button[data-op]")? {
        handle(owner, &button, &attr(&button, "data-op")?)
    } else if el.has_attribute("data-review") {
        let doc = owner.view.owner_document().ok_or(JsValue::NULL)?;
        if let Some(changes) = doc.query_selector("[data-indicator=uci-changes]")? {
            changes.unchecked_ref::<HtmlElement>().click()
        }
        Ok(())
    } else {
        owner.click(el)
    }
}

fn update(owner: &Editor, panel: &Element) -> Result<(), JsValue> {
    if panel.query_selector(".wifi-qr-code-content")?.is_some() {
        qr::draw(panel)
    } else if panel.class_list().contains("wireless-edit") {
        edit::update(owner, panel)
    } else if panel.class_list().contains("wireless-join") {
        scan::validate(owner, panel).map(drop)
    } else {
        Ok(())
    }
}

pub(crate) fn attach(
    window: &Window,
    view: &Element,
    refresh: Element,
    poll: Rc<Poll>,
) -> Result<(), JsValue> {
    let doc = view.owner_document().ok_or(JsValue::NULL)?;
    let overlay = changes::overlay(&doc)?;
    widgets::lists(&overlay)?;
    super::files::bind(&overlay)?;
    let page = Rc::new(Editor::new(view)?);
    let owner = page.clone();
    listen(&doc, "click", move |event| {
        if let Some(el) = target(&event) {
            if el.has_attribute("data-review")
                || el
                    .closest("[data-wireless-panel] .cbi-tabmenu")
                    .ok()
                    .flatten()
                    .is_some()
            {
                event.prevent_default()
            }
            if let Ok(Some(filter)) = el.closest("#station-filters button[data-station-filter]") {
                let _ = stations(
                    &owner.view,
                    filter.get_attribute("data-station-filter").as_deref(),
                );
                return;
            }
            let _ = clicked(&owner, &el);
        }
    })?;
    if let Some(panel) = view.query_selector(".wireless-migration")? {
        refresh.remove();
        let overlay = changes::overlay(&doc)?;
        overlay.append_child(&panel)?;
        return changes::present(&overlay, ".wireless-migration");
    }
    for kind in ["keyup", "change", "focusout"] {
        let owner = page.clone();
        listen(&doc, kind, move |event| {
            if let Some(el) = target(&event)
                && let Ok(Some(panel)) = el.closest("[data-wireless-panel]")
            {
                if kind == "change" && el.matches("[data-name=ieee80211w] select").unwrap_or(false)
                {
                    let _ = panel.remove_attribute("data-auto-pmf");
                }
                let _ = update(&owner, &panel);
            }
        })?;
    }
    let owner = page.clone();
    listen(&doc, "keydown", move |e| {
        if let Some(k) = e.dyn_ref::<KeyboardEvent>()
            && k.key() == "Enter"
            && let Some(el) = target(&e)
            && let Ok(Some(panel)) = el.closest("[data-wireless-panel]")
        {
            if el.class_list().contains("create-item-input")
                && let Ok(Some(menu)) = el.closest(".cbi-dropdown")
            {
                e.prevent_default();
                if el.closest(".cbi-dynlist").ok().flatten().is_some() {
                    let _ = widgets::custom_choice(&el);
                } else {
                    let _ = choices::create(&menu, &el);
                }
                let _ = update(&owner, &panel);
            } else {
                let _ = widgets::keyboard(&owner, k, &el);
            }
        }
    })?;
    let root = view.clone();
    listen(window, "resize", move |_| {
        let _ = measure(&root);
    })?;
    measure(view)?;
    let path = window.location().pathname()?;
    status::install(window, refresh, poll.clone(), 5000, move || {
        let _ = tick(&page, &poll, &path);
    })
}
