//! Mobile navigation shares the authorized links rendered for search and the rail.
use crate::listen;
use std::cell::Cell;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlDialogElement, HtmlElement};

// Copy links only on first use. The search order and the rail's active item
// must remain independent of the order shown in the console.
fn populate(doc: &Document) -> Result<(), JsValue> {
    for (id, selectors) in [
        (
            "console-grid",
            &[
                "#common [data-console=graphs]",
                "#common [data-console=topology]",
                "#common [data-console=network]",
                "#common [data-console=radio]",
            ][..],
        ),
        ("console-access", &["#common [data-console=access]"][..]),
        ("console-system", &["#common [data-console=system]"][..]),
        (
            "console-nav",
            &[
                "#rail a.quick:is([data-group='0'],[data-group='1'])",
                "#rail a.quick:not([data-group='0'],[data-group='1'])",
            ][..],
        ),
    ] {
        let dest = doc.get_element_by_id(id).ok_or(JsValue::NULL)?;
        let button = dest.query_selector("button")?;
        for selector in selectors {
            let links = doc.query_selector_all(selector)?;
            for i in 0..links.length() {
                let link = links
                    .item(i)
                    .ok_or(JsValue::NULL)?
                    .clone_node_with_deep(true)?
                    .dyn_into::<Element>()?;
                link.remove_attribute("aria-current")?;
                dest.insert_before(&link, button.as_deref())?;
            }
        }
    }
    Ok(())
}

// HomeLab OS UniFiShell uses consecutive scroll positions, in CSS pixels.
// Slow movements inside the dead band leave the current state alone.
fn collapse(previous: f64, y: f64) -> Option<bool> {
    if y < 40.0 || y - previous < -14.0 {
        Some(false)
    } else if y - previous > 18.0 {
        Some(true)
    } else {
        None
    }
}

fn active(rail: &Element) -> Result<HtmlElement, JsValue> {
    Ok(rail
        .query_selector("a.quick[aria-current],#launcher")?
        .ok_or(JsValue::NULL)?
        .dyn_into()?)
}

fn compact(rail: &Element, shrink: bool) -> Result<(), JsValue> {
    if shrink == rail.has_attribute("data-collapsed") {
        return Ok(());
    }
    if shrink {
        let button = rail.query_selector("#expand-rail")?.ok_or(JsValue::NULL)?;
        let icon = active(rail)?.query_selector("svg")?.ok_or(JsValue::NULL)?;
        button.replace_children_with_node_1(&icon.clone_node_with_deep(true)?);
        rail.set_attribute("data-collapsed", "")
    } else {
        rail.remove_attribute("data-collapsed")
    }
}

pub(super) fn install(doc: &Document, console: &HtmlDialogElement) -> Result<(), JsValue> {
    let get = |id| doc.get_element_by_id(id).ok_or(JsValue::NULL);
    let owner = doc.clone();
    let panel = console.clone();
    let body = get("console-body")?;
    listen(get("launcher")?.as_ref(), "click", move |_| {
        if !panel.has_attribute("data-ready") {
            if populate(&owner).is_err() {
                return;
            }
            let _ = panel.set_attribute("data-ready", "");
        }
        if panel.show_modal().is_ok() {
            body.set_scroll_top(0);
        }
    })?;
    let rail = get("rail")?;
    let target = rail.clone();
    listen(get("expand-rail")?.as_ref(), "click", move |_| {
        let _ = compact(&target, false);
        if let Ok(link) = active(&target) {
            let _ = link.focus();
        }
    })?;
    let window = doc.default_view().ok_or(JsValue::NULL)?;
    let Some(mobile) = window.match_media("(max-width:767px)")? else {
        return Ok(());
    };
    for (target, event) in [(mobile.as_ref(), "change"), (window.as_ref(), "hashchange")] {
        let nav = rail.clone();
        listen(target, event, move |_| {
            let _ = compact(&nav, false);
        })?;
    }
    let view = window.clone();
    let last = Cell::new(window.scroll_y()?);
    listen(&window, "scroll", move |_| {
        if let Ok(y) = view.scroll_y()
            && let Some(shrink) = collapse(last.replace(y), y)
            && mobile.matches()
        {
            let _ = compact(&rail, shrink);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::collapse;

    #[test]
    fn keeps_navigation_open_at_the_top_and_ignores_small_scrolls() {
        assert_eq!(collapse(0.0, 39.5), Some(false));
        assert_eq!(collapse(21.0, 40.0), Some(true));
        assert_eq!(collapse(31.0, 49.0), None);
        assert_eq!(collapse(49.0, 67.0), None);
        assert_eq!(collapse(67.0, 53.0), None);
        assert_eq!(collapse(53.0, 71.5), Some(true));
        assert_eq!(collapse(71.5, 57.0), Some(false));
    }
}
