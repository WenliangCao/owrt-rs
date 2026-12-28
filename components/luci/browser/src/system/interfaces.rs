//! The network form owns unsaved globals. Link polling never replaces
//! them. Install a new form only after a guarded write and session readback.
mod editor;
mod link;
use super::{
    Action, Editor, Poll, Value, attr, changes, child, choices, dialog, grid, listen, poll_text,
    tabs, target, value,
    widgets::{self, items},
};
use crate::{check::interfaces::global_problem, status};
use js_sys::{Array, Object};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, KeyboardEvent, Window};

fn globals(view: &Element) -> Result<JsValue, JsValue> {
    let sections = Array::new();
    for row in items(view, "[data-global]")? {
        let entries = Array::new();
        for field in items(&row, ".cbi-value[data-name]:not(.hidden)")? {
            let key = attr(&field, "data-name")?;
            let v = if let Some(menu) = field.query_selector(".cbi-dropdown")? {
                choices::read(&menu)?
            } else {
                widgets::field_value(&field)?
            };
            entries.push(&Array::of2(&key.into(), &v));
        }
        sections.push(&Array::of2(
            &attr(&row, "data-section-id")?.into(),
            &Object::from_entries(&entries)?.into(),
        ));
    }
    Ok(Object::from_entries(&sections)?.into())
}

fn validate(editor: &Editor) -> Result<Option<String>, JsValue> {
    let mut first = None;
    for row in items(&editor.view, "[data-global]")? {
        let mode = value(&child(&row, "select")?)?;
        let visible = matches!(mode.as_str(), "1" | "2");
        child(&row, "[data-name=steering_flows]")?
            .class_list()
            .toggle_with_force("hidden", !visible)?;
        for field in items(&row, ".cbi-value[data-name]:not(.hidden)")? {
            let key = attr(&field, "data-name")?;
            let input = child(&field, ".cbi-dropdown,input,select")?;
            let raw = if input.get_attribute("type").as_deref() == Some("checkbox") {
                u8::from(widgets::checked(&input)?).to_string()
            } else {
                value(&input)?
            };
            let problem = global_problem(&key, &raw);
            input
                .class_list()
                .toggle_with_force("cbi-input-invalid", problem.is_some())?;
            if let Some(problem) = problem {
                let message = editor
                    .tr("Expecting: %s")
                    .replace("%s", &editor.tr(problem));
                input.set_attribute("data-tooltip", &message)?;
                input.set_attribute("data-tooltip-style", "error")?;
                if first.is_none() {
                    let title = child(&field, "label")?.text_content().unwrap_or_default();
                    let text = editor
                        .tr("Option \"%s\" contains an invalid input value.")
                        .replace("%s", &title);
                    first = Some(format!("{text} {message}"));
                }
            } else {
                input.remove_attribute("data-tooltip")?;
                input.remove_attribute("data-tooltip-style")?;
            }
        }
    }
    Ok(first)
}

fn initialize(view: &Element) -> Result<(), JsValue> {
    for menu in items(view, "[data-global] .cbi-dropdown")? {
        let v = attr(&child(&menu, "input[type=hidden]")?, "value")?;
        dialog::set(&menu, "value", &v.into())?;
    }
    Ok(())
}

fn refresh(view: &Element, reply: &str, apply: Option<Action>) -> Result<(), JsValue> {
    let active = view
        .query_selector(".cbi-tabmenu li.cbi-tab")?
        .and_then(|tab| tab.get_attribute("data-tab"))
        .unwrap_or_else(|| "interface".into());
    if !super::update_form(view, "#view[data-interfaces]", reply, apply)? {
        return Ok(());
    }
    tabs::select(view, &active, true)?;
    initialize(view)
}

fn send(
    editor: &Editor,
    button: &Element,
    command: &Array,
    apply: Option<Action>,
) -> Result<(), JsValue> {
    let before = attr(&editor.view, "data-before")?;
    let command = dialog::encode(command)?;
    let view = editor.view.clone();
    editor.request(
        button,
        &format!("before={before}&command={command}"),
        move |reply| refresh(&view, &reply, apply),
    )
}

pub(super) fn save(
    editor: &Editor,
    button: &Element,
    apply: Option<Action>,
) -> Result<(), JsValue> {
    if let Some(problem) = validate(editor)? {
        return editor.error(&problem);
    }
    let operation = if let Some(action) = button.get_attribute("data-action") {
        let row = button.closest("tr[data-sid]")?.ok_or(JsValue::NULL)?;
        Array::of2(&action.into(), &attr(&row, "data-sid")?.into())
    } else {
        Array::of1(&"save".into())
    };
    send(
        editor,
        button,
        &Array::of2(&operation, &globals(&editor.view)?),
        apply,
    )
}

fn clicked(editor: &Editor, el: &Element) -> Result<(), JsValue> {
    if el.closest("[disabled],[aria-disabled=true]")?.is_some()
        || editor.view.has_attribute("data-pending")
        || editor.view.has_attribute("data-checking")
    {
        return Ok(());
    }
    if let Some(menu) = editor.view.query_selector(".cbi-dropdown[open]")?
        && !menu.contains(Some(el))
    {
        changes::fold(&menu)?
    }
    if let Some(button) = el.closest("button[data-action]")? {
        let action = attr(&button, "data-action")?;
        match action.as_str() {
            "restart" | "stop" => link::arm(editor, &button, &action),
            "interface-remove" | "device-remove" => save(editor, &button, None),
            "interface-edit" | "interface-add" | "device-edit" | "device-add" => {
                editor::open(editor, &button, &action)
            }
            _ => Ok(()),
        }
    } else if let Some(menu) = el.closest("[data-global] .cbi-dropdown")? {
        choices::click(&menu, el)?;
        validate(editor).map(drop)
    } else if el.closest("[data-review]")?.is_some() {
        let doc = editor.view.owner_document().ok_or(JsValue::NULL)?;
        if let Some(changes) = doc.query_selector("[data-indicator=uci-changes]")? {
            changes.unchecked_ref::<HtmlElement>().click();
        }
        Ok(())
    } else {
        editor.click(el)
    }
}

pub(crate) fn attach(
    window: &Window,
    view: &Element,
    refresh: Element,
    poll: Rc<Poll>,
) -> Result<(), JsValue> {
    let page = Rc::new(Editor::new(view)?);
    let doc = view.owner_document().ok_or(JsValue::NULL)?;
    if let Some(panel) = view.query_selector(".interface-migration")? {
        refresh.remove();
        let overlay = changes::overlay(&doc)?;
        overlay.append_child(&panel)?;
        let button = child(&panel, "button")?;
        listen(&button, "click", move |e| {
            if let Some(button) = target(&e) {
                let _ = send(
                    &page,
                    &button,
                    &Array::of1(&"migrate".into()),
                    Some(Action::Checked),
                );
            }
        })?;
        return changes::present(&overlay, ".interface-migration");
    }
    tabs::attach(window, view.clone())?;
    initialize(view)?;
    editor::attach(&page)?;
    let owner = page.clone();
    listen(view, "click", move |e| {
        if let Some(el) = target(&e) {
            if el.has_attribute("data-review") {
                e.prevent_default();
            }
            let _ = clicked(&owner, &el);
        }
    })?;
    let owner = page.clone();
    listen(&doc, "click", move |e| {
        if let Some(button) = target(&e)
            && button.has_attribute("data-stop")
        {
            let _ = link::decide(&owner, &button);
        }
    })?;
    for event in ["change", "keyup", "focusout"] {
        let owner = page.clone();
        listen(view, event, move |e| {
            if let Some(el) = target(&e)
                && el.closest("[data-global]").ok().flatten().is_some()
            {
                let _ = validate(&owner);
            }
        })?;
    }
    let owner = page.clone();
    listen(view, "keydown", move |e| {
        if let Some(k) = e.dyn_ref::<KeyboardEvent>()
            && !k.default_prevented()
            && let Some(el) = target(&e)
            && let Ok(Some(menu)) = el.closest("[data-global] .cbi-dropdown")
            && matches!(el.closest("[disabled],[aria-disabled=true]"), Ok(None))
            && !owner.view.has_attribute("data-pending")
            && !owner.view.has_attribute("data-checking")
        {
            if k.key() == "Enter" && el.class_list().contains("create-item-input") {
                e.prevent_default();
                let _ = choices::create(&menu, &el);
                let _ = validate(&owner);
            } else if matches!(k.key().as_str(), "Enter" | " ") {
                if !el.class_list().contains("create-item-input") {
                    e.prevent_default();
                    let _ = clicked(&owner, &el);
                }
            } else {
                let _ = widgets::keyboard(&owner, k, &el);
            }
        }
    })?;
    let path = window.location().pathname()?;
    status::install(window, refresh, poll.clone(), 5000, move || {
        let _ = link::tick(&page, &poll, &path);
    })
}
