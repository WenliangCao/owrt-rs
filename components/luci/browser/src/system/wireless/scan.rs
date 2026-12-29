//! Keep prior observations for this dialog only. A late response cannot
//! resurrect a dismissed or paused scan. The displayed SSID is never HTML.
use super::{
    Editor, Value, attr, child, choices, dialog, inspect, items, send, show, value, widgets,
    wireless,
};
use crate::post;
use js_sys::{Array, JSON};
use std::collections::BTreeMap;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement};

pub(super) fn open(owner: &Editor, radio: &str) -> Result<(), JsValue> {
    let panel = show(owner, &child(&owner.view, "#wireless-scan")?.inner_html())?;
    panel.set_attribute("data-radio", radio)
}

struct Observation {
    key: (std::cmp::Reverse<i32>, i32, String, String),
    row: Element,
}

fn observation(row: Element, data: &Value, quality: i32) -> Observation {
    let name = data.get("ssid");
    Observation {
        key: (
            std::cmp::Reverse(quality),
            data.get("channel").number() as i32,
            if name.present() {
                name.raw()
            } else {
                String::new()
            },
            data.get("bssid").raw(),
        ),
        row,
    }
}

fn render(panel: &Element, values: &Value) -> Result<(), JsValue> {
    if !values.is_list() {
        return Err(JsValue::NULL);
    }
    let doc = panel.owner_document().ok_or(JsValue::NULL)?;
    let table = child(panel, "table")?;
    let mut rows = BTreeMap::new();
    for row in items(&table, "tr[data-bss]")? {
        let data = Value(JSON::parse(&attr(&row, "data-bss")?)?);
        let q = attr(&row, "data-quality")?.parse().unwrap_or_default();
        for member in items(&row, "td > span")? {
            member.set_attribute("style", "opacity:0.5")?
        }
        rows.insert(data.get("bssid").raw(), observation(row, &data, q));
    }
    let mut recent = BTreeMap::new();
    for item in values.items().take(1024) {
        let data = item.get("bss");
        if !data.is_map() || !item.get("html").0.is_string() {
            continue;
        }
        let quality = item.get("quality").number() as i32;
        let row = doc.create_element("tr")?;
        row.set_attribute("data-bss", &data.compact())?;
        row.set_attribute("data-quality", &quality.to_string())?;
        row.set_inner_html(&item.get("html").raw());
        let key = data.get("bssid").raw();
        rows.remove(&key);
        recent.insert(key, observation(row, &data, quality));
    }
    let mut sorted: Vec<_> = recent
        .into_values()
        .chain(rows.into_values())
        .take(1024)
        .collect();
    sorted.sort_unstable_by(|a, b| a.key.cmp(&b.key));
    for old in items(&table, "tr:not(.table-titles)")? {
        old.remove()
    }
    if sorted.is_empty() {
        let empty = doc.create_element("tr")?;
        empty.set_class_name("tr placeholder");
        let cell = doc.create_element("td")?;
        cell.set_class_name("td col-2 middle center");
        cell.set_text_content(Some(&attr(&table, "data-empty")?));
        empty.append_child(&cell)?;
        table.append_child(&empty)?;
        return Ok(());
    }
    for header in items(&table, "th:not(.cbi-section-actions)")? {
        header.set_attribute("data-sortable-row", "true")?;
    }
    for (i, obs) in sorted.into_iter().enumerate() {
        obs.row.set_class_name(if i % 2 == 0 {
            "tr cbi-rowstyle-1"
        } else {
            "tr cbi-rowstyle-2"
        });
        table.append_child(&obs.row)?;
    }
    crate::sort::refresh_rows(&table)
}

pub(super) fn refresh(owner: &Editor, panel: &Element, path: &str) -> Result<(), JsValue> {
    let stop = child(panel, "[data-state]")?;
    if stop.get_attribute("data-state").as_deref() != Some("stop")
        || panel.has_attribute("data-scanning")
    {
        return Ok(());
    }
    let payload = Array::of2(&"scan".into(), &attr(panel, "data-radio")?.into());
    let params = format!(
        "token={}&before={}&inspect={}",
        attr(&owner.view, "data-token")?,
        attr(&owner.view, "data-before")?,
        dialog::encode(&payload)?
    );
    let target = panel.clone();
    let view = owner.clone();
    let finish = stop.clone();
    panel.set_attribute("data-scanning", "")?;
    let result = post(path, &params, 30_000, move |code, body| {
        // A pause followed by a quick resume must still retire this reply.
        let stale = target.get_attribute("data-scanning").as_deref() == Some("discard");
        let _ = target.remove_attribute("data-scanning");
        if stale {
            return;
        }
        if !target.is_connected() || finish.get_attribute("data-state").as_deref() != Some("stop") {
            return;
        }
        let _ = finish.remove_attribute("disabled");
        let _ = finish.remove_attribute("style");
        let _ = finish.class_list().remove_1("spinning");
        if code != 200
            || JSON::parse(&body)
                .and_then(|v| render(&target, &Value(v)))
                .is_err()
        {
            let _ = finish.set_attribute("data-state", "start");
            finish.set_text_content(Some(&view.tr("Start refresh")));
            let _ = view.error(&format!("{} ({code})", view.tr("Request failed")));
        }
    });
    if result.is_err() {
        panel.remove_attribute("data-scanning")?
    }
    result
}

pub(super) fn pause(owner: &Editor, button: &Element) -> Result<(), JsValue> {
    if attr(button, "data-state")? == "stop" {
        if let Some(scan) = button.closest(".wireless-scan[data-scanning]")? {
            scan.set_attribute("data-scanning", "discard")?;
        }
        button.set_attribute("data-state", "start")?;
        button.set_text_content(Some(&owner.tr("Start refresh")));
    } else {
        button.set_attribute("data-state", "stop")?;
        button.set_text_content(Some(&owner.tr("Stop refresh")));
        button.class_list().add_1("spinning")?;
        button.set_attribute("disabled", "")?;
        // Rejoin the existing poll cycle. Resuming is not an extra scan.
    }
    Ok(())
}

pub(super) fn join(owner: &Editor, panel: &Element, button: &Element) -> Result<(), JsValue> {
    let row = button.closest("tr[data-bss]")?.ok_or(JsValue::NULL)?;
    let bss = JSON::parse(&attr(&row, "data-bss")?)?;
    let payload = Array::of3(&"join".into(), &attr(panel, "data-radio")?.into(), &bss);
    child(panel, "[data-state]")?.set_attribute("data-state", "start")?;
    inspect(owner, button, &payload)
}

pub(super) fn initialize(
    owner: &Editor,
    panel: &Element,
    candidate: JsValue,
) -> Result<(), JsValue> {
    panel.set_attribute("data-bss", &Value(candidate).compact())?;
    validate(owner, panel)?;
    let key = if attr(panel, "data-pass")?.is_empty() {
        "name"
    } else {
        "password"
    };
    child(panel, &format!("[data-name={key}] input"))?
        .unchecked_ref::<HtmlElement>()
        .focus()
}

pub(super) fn validate(owner: &Editor, panel: &Element) -> Result<bool, JsValue> {
    let used = attr(panel, "data-used")?;
    let pass = attr(panel, "data-pass")?;
    let mut valid = true;
    for input in items(panel, ".cbi-input-text,.cbi-input-password")? {
        let field = input.closest(".cbi-value")?.ok_or(JsValue::NULL)?;
        let key = attr(&field, "data-name")?;
        let val = value(&input)?;
        let kind = if key == "password" { &pass } else { &key };
        let problem = if val.is_empty() && matches!(key.as_str(), "name" | "ssid" | "password") {
            Some("non-empty value")
        } else if key == "name" && used.split_whitespace().any(|s| s == val) {
            Some("The network name is already used")
        } else {
            wireless::join_problem(kind, &val)
        };
        input
            .class_list()
            .toggle_with_force("cbi-input-invalid", problem.is_some())?;
        if let Some(error) = problem {
            let mut message = owner.tr(error);
            if error != "The network name is already used" {
                message = owner.tr("Expecting: %s").replace("%s", &message)
            }
            input.set_attribute("data-tooltip", &message)?;
            input.set_attribute("data-tooltip-style", "error")?;
            valid = false;
        } else {
            input.remove_attribute("data-tooltip")?;
            input.remove_attribute("data-tooltip-style")?;
        }
    }
    Ok(valid)
}

pub(super) fn submit(owner: &Editor, panel: &Element, button: &Element) -> Result<(), JsValue> {
    if !validate(owner, panel)? {
        return Ok(());
    }
    let read = |key| -> Result<String, JsValue> {
        Ok(panel
            .query_selector(&format!("[data-name={key}] input"))?
            .as_ref()
            .map(value)
            .transpose()?
            .unwrap_or_default())
    };
    let check = |key| -> Result<bool, JsValue> {
        Ok(panel
            .query_selector(&format!("[data-name={key}] input"))?
            .as_ref()
            .map(widgets::checked)
            .transpose()?
            .unwrap_or_default())
    };
    let settings = Array::new();
    settings.push(&read("name")?.into());
    settings.push(&choices::read(&child(
        panel,
        "[data-name=zone] .cbi-dropdown",
    )?)?);
    settings.push(&read("ssid")?.into());
    settings.push(&read("password")?.into());
    settings.push(&check("replace")?.into());
    settings.push(&check("bssid")?.into());
    let bss = JSON::parse(&attr(panel, "data-bss")?)?;
    send(
        owner,
        button,
        &Array::of4(
            &"join".into(),
            &attr(panel, "data-radio")?.into(),
            &bss,
            &settings,
        ),
        None,
    )
}
