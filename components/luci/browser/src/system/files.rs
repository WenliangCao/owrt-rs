//! File picker in the live modal. Listing and upload are immediate; the
//! containing form only stages the selected path. Keep file bytes in a Blob.
use super::{Editor, attr, child, dialog::set, target, value, widgets::items};
use crate::{html::escape, listen, request, sort, transfer, value::Value};
use js_sys::{Date, JSON, encode_uri_component};
use std::fmt::Write as _;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, ProgressEvent};

const ROOT: &str = "/etc/luci-uploads";
const OPEN: &str = ".open-file-browser";
const HIDDEN: &str = "input[type=hidden]";
const BROWSER: &str = ".cbi-filebrowser";
fn icon(form: &Editor, dir: bool) -> String {
    let (svg, word) = if dir {
        ("folder", "Directory")
    } else {
        ("file", "File")
    };
    format!(
        r#"<img src="/luci-static/resources/cbi/{svg}.svg" width="16" title="{}" class="middle">"#,
        escape(&form.tr(word))
    )
}
fn truncated(path: &str) -> String {
    let mut chars = path.chars();
    if path.chars().count() <= 50 {
        return path.to_owned();
    }
    let mut s = chars.by_ref().take(25).collect::<String>();
    s.push('…');
    s.extend(chars.rev().take(25).collect::<Vec<_>>().into_iter().rev());
    s
}
fn size(mut bytes: f64) -> String {
    if bytes <= 1000. {
        return format!("{bytes} B");
    }
    let mut unit = "";
    for prefix in ["K", "M", "G", "T", "P", "E"] {
        if bytes <= 1000. {
            break;
        }
        bytes /= 1000.;
        unit = prefix;
    }
    format!("{bytes:.2} {unit}B")
}
pub(super) fn select(
    form: &Editor,
    field: &Element,
    path: &str,
    bytes: Option<f64>,
) -> Result<(), JsValue> {
    let button = child(field, OPEN)?;
    if path.is_empty() {
        button.set_text_content(Some(&form.tr("Select file…")));
    } else {
        let label = bytes
            .map(size)
            .unwrap_or_else(|| form.tr("File not accessible"));
        button.set_inner_html(&format!(
            "{} {} ({})",
            icon(form, false),
            escape(&truncated(path)),
            escape(&label)
        ));
    }
    set(&child(field, HIDDEN)?, "value", &path.into())?;
    close(field)
}
fn close(field: &Element) -> Result<(), JsValue> {
    child(field, BROWSER)?.class_list().remove_1("open")?;
    child(field, OPEN)?.remove_attribute("style")
}

fn paint(form: &Editor, field: &Element, path: &str, entries: &Value) -> Result<(), JsValue> {
    if !field.is_connected() {
        return Ok(());
    }
    let current = value(&child(field, HIDDEN)?)?;
    let tr = |s| escape(&form.tr(s));
    let mut html = format!(r##"<p><a href="#" data-dir="{ROOT}">{ROOT}</a>"##);
    let mut dir = ROOT.to_owned();
    for part in path
        .strip_prefix(ROOT)
        .unwrap_or_default()
        .split('/')
        .filter(|v| !v.is_empty())
    {
        dir.push('/');
        dir.push_str(part);
        let _ = write!(
            html,
            r##" » <a href="#" data-dir="{}">{}</a>"##,
            escape(&dir),
            escape(part)
        );
    }
    html.push_str("</p><ul>");
    let mut records: Vec<_> = entries
        .items()
        .map(|row| {
            let directory = row.get("type").raw() == "directory";
            (directory, row.get("name").0, row)
        })
        .collect();
    let cmp = sort::numeric_order()?;
    records.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| cmp(&a.1, &b.1)));
    if records.is_empty() {
        let _ = write!(html, "<em>{}</em>", tr("No entries in this directory"));
    }
    for (directory, _, item) in records {
        let data = if directory { "dir" } else { "pick" };
        let name = item.get("name").raw();
        let full = format!("{path}/{name}");
        let style = if full == current {
            r#" style="font-weight:bold""#
        } else {
            ""
        };
        let stamp = Date::new(&(item.get("mtime").number() * 1000.).into());
        let _ = write!(
            html,
            r##"<li data-name="{}" data-path="{}"><div class="name">{} <a href="#" data-{data}="{}" data-size="{}"{style}>{}</a></div><div class="mtime hide-xs"> {:04}-{:02}-{:02} {:02}:{:02}:{:02} </div><div>"##,
            escape(&name),
            escape(&full),
            icon(form, directory),
            escape(&full),
            item.get("size").number(),
            escape(&name),
            stamp.get_full_year(),
            stamp.get_month() + 1,
            stamp.get_date(),
            stamp.get_hours(),
            stamp.get_minutes(),
            stamp.get_seconds()
        );
        if full == current {
            let _ = write!(
                html,
                r#"<button class="btn" data-clear>{}</button>"#,
                tr("Deselect")
            );
        }
        let _ = write!(
            html,
            r#"<button class="btn cbi-button-negative" data-delete>{}</button></div></li>"#,
            tr("Delete")
        );
    }
    let _ = write!(
        html,
        r##"</ul><div class="right"><a href="#" class="btn cbi-button-positive" data-show>{}</a><div class="upload" style="display:none"><input type="file" style="display:none"><button class="btn" data-browse>{}</button><div><input type="text" placeholder="{}"></div><button class="btn cbi-button-save" data-upload disabled>{}</button></div><a href="#" class="btn" data-cancel>{}</a></div>"##,
        tr("Upload file…"),
        tr("Browse…"),
        tr("Filename"),
        tr("Upload file"),
        tr("Cancel")
    );
    let browser = child(field, BROWSER)?;
    browser.set_attribute("data-path", path)?;
    browser.set_inner_html(&html);
    browser.class_list().add_1("open")?;
    child(field, OPEN)?.set_attribute("style", "display:none")
}

fn list(form: &Editor, field: &Element, path: String) -> Result<(), JsValue> {
    let view = child(field, BROWSER)?;
    if let Some(ul) = view.query_selector("ul")? {
        ul.set_inner_html(&format!(
            r#"<em class="spinning">{}</em>"#,
            escape(&form.tr("Loading directory contents…"))
        ));
    }
    let button = child(field, OPEN)?;
    let raw = String::from(encode_uri_component(&path));
    let editor = form.clone();
    let picker = field.clone();
    form.request(&button, &format!("file=list&path={raw}"), move |reply| {
        paint(&editor, &picker, &path, &Value(JSON::parse(&reply)?))
    })
}

fn remove(form: &Editor, field: &Element, el: &Element) -> Result<(), JsValue> {
    let row = el.closest("li")?.ok_or(JsValue::NULL)?;
    let name = attr(&row, "data-name")?;
    let path = attr(&row, "data-path")?;
    let question = if row.query_selector("[data-dir]")?.is_some() {
        r#"Do you really want to delete the "%s" directory recursively?"#
    } else {
        r#"Do you really want to delete "%s" ?"#
    };
    if !web_sys::window()
        .ok_or(JsValue::NULL)?
        .confirm_with_message(&form.tr(question).replace("%s", &name))?
    {
        return Ok(());
    }
    let dir = attr(&child(field, BROWSER)?, "data-path")?;
    let raw = String::from(encode_uri_component(&path));
    let editor = form.clone();
    let picker = field.clone();
    form.request(el, &format!("file=remove&path={raw}"), move |_| {
        if value(&child(&picker, HIDDEN)?)? == path {
            select(&editor, &picker, "", None)?;
        }
        list(&editor, &picker, dir)
    })
}

fn upload(form: &Editor, field: &Element, el: &Element) -> Result<(), JsValue> {
    let browser = child(field, BROWSER)?;
    let name = value(&child(&browser, "input[type=text]")?)?;
    let name = name.trim();
    if name.is_empty()
        || name.contains('/')
        || name.starts_with('.')
        || name.chars().any(char::is_control)
    {
        return Ok(());
    }
    let file = transfer::file(&browser)?;
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let existing = items(&browser, "li[data-name]")?
        .into_iter()
        .find(|row| row.get_attribute("data-name").as_deref() == Some(name));
    let mode = if let Some(row) = existing {
        if row.query_selector("[data-dir]")?.is_some() {
            return window
                .alert_with_message(&form.tr("A directory with the same name already exists."));
        }
        if !window.confirm_with_message(
            &form
                .tr(r#"Overwrite existing file "%s" ?"#)
                .replace("%s", name),
        )? {
            return Ok(());
        }
        'R'
    } else {
        'N'
    };
    let path = window.location().pathname()?;
    let dir = attr(&browser, "data-path")?;
    let token = attr(&form.view, "data-token")?;
    let body = transfer::body(format!("{mode}{token}{dir}/{name}\n"), &file)?;
    let progress = el.clone();
    let editor = form.clone();
    let picker = field.clone();
    let button = el.clone();
    form.view.set_attribute("data-pending", "")?;
    el.set_attribute("disabled", "")?;
    let result = request(
        &path,
        0,
        move |code, _| {
            let _ = editor.view.remove_attribute("data-pending");
            let _ = button.remove_attribute("disabled");
            button.set_text_content(Some(&editor.tr("Upload file")));
            if code != 200 {
                let _ = window.alert_with_message(
                    &editor
                        .tr("Upload request failed: %s")
                        .replace("%s", &code.to_string()),
                );
            }
            if picker.is_connected() {
                let _ = list(&editor, &picker, dir);
            }
        },
        move |xhr| {
            xhr.set_request_header("Content-Type", "application/octet-stream")?;
            let upload = xhr.upload()?;
            listen(&upload, "progress", move |event| {
                if let Some(p) = event.dyn_ref::<ProgressEvent>()
                    && p.length_computable()
                    && p.total() > 0.
                {
                    progress
                        .set_text_content(Some(&format!("{:.2}%", p.loaded() * 100. / p.total())));
                }
            })?;
            xhr.send_with_opt_blob(Some(&body))
        },
    );
    if result.is_err() {
        form.view.remove_attribute("data-pending")?;
        el.remove_attribute("disabled")?;
    }
    result
}

pub(super) fn click(form: &Editor, field: &Element, el: &Element) -> Result<(), JsValue> {
    if el.closest(OPEN)?.is_some() {
        let path = value(&child(field, HIDDEN)?)?;
        let directory = path
            .rsplit_once('/')
            .map(|(p, _)| p)
            .filter(|p| *p == ROOT || p.starts_with("/etc/luci-uploads/"))
            .unwrap_or(ROOT);
        return list(form, field, directory.to_owned());
    }
    if let Some(path) = el.get_attribute("data-dir") {
        return list(form, field, path);
    }
    if let Some(path) = el.get_attribute("data-pick") {
        return select(form, field, &path, attr(el, "data-size")?.parse().ok());
    }
    if el.has_attribute("data-clear") {
        return select(form, field, "", None);
    }
    if el.has_attribute("data-cancel") {
        return close(field);
    }
    if el.has_attribute("data-delete") {
        return remove(form, field, el);
    }
    if el.has_attribute("data-upload") {
        return upload(form, field, el);
    }
    if el.has_attribute("data-show") || el.has_attribute("data-browse") {
        let container = child(field, ".upload")?;
        child(field, "[data-show]")?.set_attribute("style", "display:none")?;
        container.remove_attribute("style")?;
        child(&container, "input[type=file]")?
            .dyn_into::<HtmlElement>()?
            .click();
    }
    Ok(())
}

pub(super) fn bind(panel: &Element) -> Result<(), JsValue> {
    listen(panel, "change", move |event| {
        let Some(input) = target(&event) else { return };
        if let Ok(Some(row)) = input.closest(".upload")
            && matches!(input.matches("input[type=file]"), Ok(true))
            && let (Ok(file), Ok(name), Ok(button)) = (
                transfer::file(&row),
                child(&row, "input[type=text]"),
                child(&row, "[data-upload]"),
            )
        {
            let _ = set(&name, "value", &file.name().into());
            let _ = button.remove_attribute("disabled");
        }
    })
}
