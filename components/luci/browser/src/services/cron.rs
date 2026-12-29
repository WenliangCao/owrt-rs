//! Inline scheduler over the existing revision-checked raw editor.
mod file;
use super::{attr, field, tr};
use crate::{changes, html::escape, listen, notice};
use std::fmt::Write as _;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlInputElement, HtmlTextAreaElement, Window};

fn find(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?.ok_or(JsValue::NULL)
}
fn input(panel: &Element, selector: &str) -> Result<HtmlInputElement, JsValue> {
    Ok(find(panel, selector)?.dyn_into()?)
}
fn raw(panel: &Element) -> Result<HtmlTextAreaElement, JsValue> {
    field(&panel.parent_element().ok_or(JsValue::NULL)?)
}
fn status(panel: &Element, key: &str) -> Result<(), JsValue> {
    let hint = find(panel, "#cron-status")?;
    hint.set_text_content(Some(&tr(panel, key)));
    hint.toggle_attribute_with_force("hidden", key.is_empty())?;
    Ok(())
}

fn show_form(panel: &Element, open: bool) -> Result<(), JsValue> {
    let button = find(panel, "[data-job=open]")?;
    find(&button, "span")?.set_text_content(Some(&tr(&button, if open { "close" } else { "add" })));
    button.set_attribute("aria-expanded", if open { "true" } else { "false" })?;
    find(panel, "#cron-form")?.toggle_attribute_with_force("hidden", !open)?;
    Ok(())
}

fn render(panel: &Element) -> Result<(), JsValue> {
    let area = raw(panel)?;
    let source = area.default_value()?;
    let disabled = if area.disabled() { " disabled" } else { "" };
    let mut rows = String::new();
    let mut count = 0;
    let delete = escape(&tr(panel, "delete"));
    let confirm_delete = escape(&tr(panel, "confirm-delete"));
    let off = (escape(&tr(panel, "off")), escape(&tr(panel, "confirm-off")));
    let on = (escape(&tr(panel, "on")), escape(&tr(panel, "confirm-on")));
    for job in file::jobs(&source) {
        count += 1;
        let (toggle, confirm) = if job.on { &off } else { &on };
        let _ = write!(
            rows,
            r#"<div class="gw-row" data-line="{}"><div class="gw-info"><div><span class="gw-tag">{}</span><span>{}</span></div>
        <details><summary><span>›</span><code>{}</code></summary></details></div>
        <div class="gw-actions"><button type="button" class="gw-switch" data-job="toggle" role="switch" aria-checked="{}" aria-label="{}" data-confirm="{}"{disabled}><span></span></button>
        <button type="button" class="gw-delete" data-job="delete" aria-label="{delete}" data-confirm="{confirm_delete}"{disabled}><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M1.6 3.4h8.8M4.6 1.6h2.8M2.8 3.4l.5 7h5.4l.5-7M5 5.3v3M7 5.3v3"/></svg></button></div></div>"#,
            job.start,
            escape(job.when),
            escape(job.note),
            escape(job.command),
            job.on,
            toggle,
            confirm
        );
    }
    let other = source
        .lines()
        .filter(|s| {
            let line = s.trim_start();
            !line.is_empty() && (!line.starts_with('#') || line.starts_with(file::OFF))
        })
        .count()
        != count;
    let target = find(panel, "#cron-rows")?;
    if count == 0 {
        target.set_text_content(Some(&tr(panel, if other { "unlisted" } else { "empty" })));
    } else {
        target.set_inner_html(&rows);
    }
    find(panel, "#cron-count")?
        .set_text_content(Some(&format!("{count} {}", tr(panel, "unit-label"))));
    panel.toggle_attribute_with_force("data-other", other && count != 0)?;
    update(panel)
}

fn update(panel: &Element) -> Result<(), JsValue> {
    let area = raw(panel)?;
    let dirty = area.value() != area.default_value()?;
    let time = input(panel, "#cron-time")?;
    time.set_custom_validity("");
    let when = time.value();
    let presets = panel.query_selector_all("[data-job=preset]")?;
    for idx in 0..presets.length() {
        if let Some(p) = presets.item(idx).and_then(|n| n.dyn_into::<Element>().ok()) {
            let active = attr(&p, "value")? == when;
            p.set_attribute("aria-pressed", if active { "true" } else { "false" })?;
        }
    }
    let blocked = area.disabled() || dirty;
    let list = find(panel, "#cron-rows")?;
    list.toggle_attribute_with_force("inert", dirty)?;
    find(panel, "[data-job=open]")?.toggle_attribute_with_force("disabled", blocked)?;
    find(panel, "#cron-form")?.toggle_attribute_with_force("disabled", blocked)?;
    let empty = when.trim().is_empty() || input(panel, "#cron-command")?.value().trim().is_empty();
    find(panel, "[data-job=create]")?.toggle_attribute_with_force("disabled", blocked || empty)?;
    status(
        panel,
        if dirty {
            "dirty"
        } else if panel.has_attribute("data-other") {
            "unlisted"
        } else {
            ""
        },
    )
}

fn disarm(panel: &Element) -> Result<(), JsValue> {
    if let Some(prev) = panel.query_selector("[data-armed]")? {
        prev.remove_attribute("data-armed")?;
        if let Some(label) = prev.get_attribute("data-label") {
            prev.set_attribute("aria-label", &label)?;
        }
        if let Some(checked) = prev.get_attribute("data-checked") {
            prev.set_attribute("role", "switch")?;
            prev.set_attribute("aria-checked", &checked)?;
        }
        find(&prev, ".gw-accept")?.remove();
    }
    Ok(())
}

// Match the visible double confirmation window. This is an interaction
// safeguard only. All file access goes through the same authenticated CGI.
const EXPIRE_MS: i32 = 20_000;
fn confirmed(panel: &Element, button: &Element, prompt: &str) -> Result<bool, JsValue> {
    let now = js_sys::Date::now();
    if let Ok(start) = tr(button, "armed").parse::<f64>() {
        let elapsed = now - start;
        if (0.0..400.0).contains(&elapsed) {
            return Ok(false);
        }
        if (400.0..f64::from(EXPIRE_MS)).contains(&elapsed) {
            disarm(panel)?;
            return Ok(true);
        }
    }
    disarm(panel)?;
    let text = button
        .owner_document()
        .ok_or(JsValue::NULL)?
        .create_element("span")?;
    text.set_class_name("gw-accept");
    text.set_text_content(Some(prompt));
    button.append_child(&text)?;
    if let Some(label) = button.get_attribute("aria-label") {
        button.set_attribute("data-label", &label)?;
        button.set_attribute("aria-label", prompt)?;
    }
    if let Some(checked) = button.get_attribute("aria-checked") {
        button.set_attribute("data-checked", &checked)?;
        button.remove_attribute("aria-checked")?;
        button.remove_attribute("role")?;
    }
    let stamp = now.to_string();
    button.set_attribute("data-armed", &stamp)?;
    let root = panel.clone();
    let pending = button.clone();
    changes::later(EXPIRE_MS, move || {
        if tr(&pending, "armed") == stamp {
            let _ = disarm(&root);
        }
    })?;
    Ok(false)
}

fn click(panel: &Element, button: &Element, window: &Window) -> Result<(), JsValue> {
    if panel.has_attribute("inert") || button.matches(":disabled")? {
        return Ok(());
    }
    let action = attr(button, "data-job")?;
    let area = raw(panel)?;
    let source = area.value();
    let dirty = source != area.default_value()?;
    if action == "refresh" {
        let edits = dirty
            || !input(panel, "#cron-command")?.value().is_empty()
            || !input(panel, "#cron-note")?.value().is_empty()
            || input(panel, "#cron-time")?.value() != "0 3 * * *";
        if !edits || confirmed(panel, button, &tr(panel, "refresh-confirm"))? {
            window.location().reload()?;
        }
        return Ok(());
    }
    if dirty || area.disabled() {
        return Ok(());
    }
    match action.as_str() {
        "open" => {
            disarm(panel)?;
            return show_form(
                panel,
                button.get_attribute("aria-expanded").as_deref() != Some("true"),
            );
        }
        "preset" => {
            disarm(panel)?;
            input(panel, "#cron-time")?.set_value(&attr(button, "value")?);
            return update(panel);
        }
        _ => (),
    }
    let draft = if action == "create" {
        let time = input(panel, "#cron-time")?;
        let Some(next) = file::add(
            &source,
            &time.value(),
            &input(panel, "#cron-command")?.value(),
            &input(panel, "#cron-note")?.value(),
        ) else {
            time.set_custom_validity(&tr(panel, "invalid"));
            time.report_validity();
            return Ok(());
        };
        next
    } else {
        let row = button.closest("[data-line]")?.ok_or(JsValue::NULL)?;
        let line = tr(&row, "line").parse().map_err(|_| JsValue::NULL)?;
        file::change(&source, line, action == "delete").ok_or(JsValue::NULL)?
    };
    if !confirmed(panel, button, &tr(button, "confirm"))? {
        return Ok(());
    }
    let view = panel.parent_element().ok_or(JsValue::NULL)?;
    let save = find(&view, "[data-action=save]")?;
    if !save.has_attribute("disabled") {
        super::submit(&view, &save, &window.location().pathname()?, Some(&draft))?;
        panel.toggle_attribute_with_force("data-adding", action == "create")?;
    }
    Ok(())
}

pub(super) fn finish(panel: &Element, ok: bool) -> Result<(), JsValue> {
    raw(panel)?.set_read_only(false);
    panel.remove_attribute("inert")?;
    panel.remove_attribute("aria-busy")?;
    disarm(panel)?;
    if ok {
        if panel.has_attribute("data-adding") {
            input(panel, "#cron-time")?.set_value("0 3 * * *");
            input(panel, "#cron-command")?.set_value("");
            input(panel, "#cron-note")?.set_value("");
            show_form(panel, false)?;
        }
        render(panel)?;
    }
    panel.remove_attribute("data-adding")
}

pub(super) fn attach(view: &Element, panel: Element, window: Window) -> Result<(), JsValue> {
    render(&panel)?;
    let area = raw(&panel)?;
    if area.value() == area.default_value()? {
        find(view, "#cron-raw")?.remove_attribute("open")?;
    }
    panel.remove_attribute("hidden")?;
    let root = panel.clone();
    listen(view, "input", move |_| {
        let _ = disarm(&root);
        let _ = update(&root);
    })?;
    let root = panel.clone();
    listen(&panel, "click", move |event| {
        if let Some(node) = event.target().and_then(|n| n.dyn_into::<Element>().ok())
            && let Ok(Some(button)) = node.closest("button[data-job]")
            && click(&root, &button, &window).is_err()
            && let Some(view) = root.parent_element()
        {
            let _ = notice::show(&view, &tr(&view, "command"), notice::Kind::Plain);
        }
    })
}
