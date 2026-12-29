//! Session-local changes UI. A request that edits state is sent once.
//! Only the dedicated confirmation probe may be retried during a reconnect.
//! A rollback capability is kept in memory, never in a URL or browser storage.

use crate::{listen, post};
use js_sys::{Date, JSON, Reflect, encode_uri_component};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, DomParser, Element, HtmlElement, KeyboardEvent, SupportedType};

fn window() -> Result<web_sys::Window, JsValue> {
    web_sys::window().ok_or(JsValue::NULL)
}
fn document() -> Result<Document, JsValue> {
    window()?.document().ok_or(JsValue::NULL)
}
fn attribute(node: &Element, name: &str) -> Result<String, JsValue> {
    node.get_attribute(name).ok_or(JsValue::NULL)
}
fn child(node: &Element, selector: &str) -> Result<Element, JsValue> {
    node.query_selector(selector)?.ok_or(JsValue::NULL)
}
fn visible(node: &Element, on: bool) -> Result<(), JsValue> {
    let html: &HtmlElement = node.dyn_ref().ok_or(JsValue::NULL)?;
    html.set_hidden(!on);
    html.style()
        .set_property("display", if on { "" } else { "none" })
}

pub(super) fn later(ms: i32, run: impl FnOnce() + 'static) -> Result<(), JsValue> {
    let next = Closure::<dyn FnMut()>::once(run);
    window()?
        .set_timeout_with_callback_and_timeout_and_arguments_0(next.as_ref().unchecked_ref(), ms)?;
    let _ = next.into_js_value();
    Ok(())
}

fn review(doc: &Document) -> Result<Element, JsValue> {
    doc.get_element_by_id("modal_overlay").ok_or(JsValue::NULL)
}

pub(super) fn overlay(doc: &Document) -> Result<Element, JsValue> {
    if let Some(existing) = doc.get_element_by_id("modal_overlay") {
        return Ok(existing);
    }
    let el = doc.create_element("div")?;
    el.set_id("modal_overlay");
    el.set_attribute("tabindex", "-1")?;
    doc.body().ok_or(JsValue::NULL)?.append_child(&el)?;
    Ok(el)
}

pub(super) fn present(dialog: &Element, selector: &str) -> Result<(), JsValue> {
    let panel = child(dialog, selector)?;
    let nodes = dialog.children();
    for i in 0..nodes.length() {
        if let Some(node) = nodes.item(i) {
            visible(&node, node.is_same_node(Some(&panel)))?;
        }
    }
    document()?
        .body()
        .ok_or(JsValue::NULL)?
        .class_list()
        .add_1("modal-overlay-active")?;
    dialog.set_scroll_top(0);
    dialog
        .dyn_ref::<HtmlElement>()
        .ok_or(JsValue::NULL)?
        .focus()
}

pub(super) fn close(dialog: &Element) -> Result<(), JsValue> {
    if !dialog.has_attribute("data-busy") {
        let doc = document()?;
        let body = doc.body().ok_or(JsValue::NULL)?;
        if !body.class_list().contains("modal-overlay-active") {
            return Ok(());
        }
        body.class_list().remove_1("modal-overlay-active")?;
        dialog
            .dyn_ref::<HtmlElement>()
            .ok_or(JsValue::NULL)?
            .blur()?;
        if dialog
            .query_selector(".uci-dialog:not([hidden])")?
            .is_some()
            && let Some(button) = doc.query_selector("[data-indicator=uci-changes]")?
        {
            button.unchecked_ref::<HtmlElement>().focus()?;
        }
    }
    Ok(())
}

fn install_review(body: &str) -> Result<Element, JsValue> {
    let parsed = DomParser::new()?.parse_from_string(body, SupportedType::TextHtml)?;
    install_parsed_review(&parsed)
}

pub(super) fn install_parsed_review(parsed: &Document) -> Result<Element, JsValue> {
    let dialog = review(parsed)?;
    let indicator = parsed
        .query_selector("[data-indicator=uci-changes]")?
        .ok_or(JsValue::NULL)?;
    let doc = document()?;
    if let Ok(old) = review(&doc) {
        old.remove();
    }
    if let Some(old) = doc.query_selector("[data-indicator=uci-changes]")? {
        old.remove();
    }
    doc.get_element_by_id("indicators")
        .ok_or(JsValue::NULL)?
        .append_child(&indicator)?;
    doc.body().ok_or(JsValue::NULL)?.append_child(&dialog)?;
    Ok(dialog)
}

fn replace_review(body: &str) -> Result<(), JsValue> {
    present(&install_review(body)?, ".uci-dialog")
}

// Never submit an apply until the just-staged journal was read back.
// Plain Save reloads the session projection, not a guessed local delta.
pub(super) fn saved(body: &str, action: Option<Action>) -> Result<(), JsValue> {
    let Some(action) = action.filter(|_| !body.is_empty()) else {
        return window()?.location().reload();
    };
    guarded(install_review(body)?, action)
}

pub(super) fn edit_status(
    button: &Element,
    finished: impl FnOnce() + 'static,
) -> Result<(), JsValue> {
    let (field, raw) = if let Some(value) = button.get_attribute("data-upgrades") {
        ("upgrades", value)
    } else if let Some(value) = button.get_attribute("data-radio") {
        let list = button
            .query_selector("li[selected][data-value=addlist]")?
            .is_some();
        if let Some(row) = button.closest("tr")?
            && let Some(row) = row.dyn_ref::<HtmlElement>()
        {
            row.style().set_property("opacity", "0.5")?;
        }
        (
            "radio",
            if list {
                attribute(button, "data-addlist")?
            } else {
                value
            },
        )
    } else {
        ("reservation", attribute(button, "data-reserve")?)
    };
    let claim = String::from(encode_uri_component(&raw));
    let token = String::from(encode_uri_component(&attribute(button, "data-token")?));
    button.set_attribute("disabled", "")?;
    button.class_list().add_1("spinning")?;
    let _ = button.dyn_ref::<HtmlElement>().map(HtmlElement::blur);
    let control = button.clone();
    let result = post(
        "/cgi-bin/luci/admin/status/overview",
        &format!("{field}={claim}&token={token}"),
        30_000,
        move |code, body| {
            finished();
            let _ = control.class_list().remove_1("spinning");
            if code == 200
                && ((field == "radio" && body.is_empty()) || replace_review(&body).is_ok())
            {
                return;
            }
            // Never retry an ambiguous edit. Refresh the journal and eligibility
            // from the server; they may already reflect the edit.
            if let Ok(w) = window() {
                let _ = w.location().reload();
            }
        },
    );
    if result.is_err() {
        button.class_list().remove_1("spinning")?;
        button.remove_attribute("disabled")?;
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Checked,
    Unchecked,
    Revert,
}

impl Action {
    fn path(self) -> &'static str {
        match self {
            Self::Checked => "/cgi-bin/luci/admin/uci/apply_rollback",
            Self::Unchecked => "/cgi-bin/luci/admin/uci/apply_unchecked",
            Self::Revert => "/cgi-bin/luci/admin/uci/revert",
        }
    }
}

fn number(node: &Element, name: &str) -> i32 {
    node.get_attribute(name)
        .and_then(|v| v.parse().ok())
        .unwrap_or_default()
}

fn status(dialog: &Element, label: &str, detail: &str) -> Result<(), JsValue> {
    if label != "remaining" {
        dialog.remove_attribute("data-confirming")?;
    }
    let panel = child(dialog, "#progress")?;
    let warning = matches!(
        label,
        "error" | "failed" | "offline" | "uncertain" | "expired"
    );
    let choices = label == "offline";
    let spinning = matches!(label, "revert" | "apply" | "remaining" | "expired");
    let style = if warning { "warning" } else { "notice" };
    panel.set_class_name(&format!(
        "modal alert-message {style}{}",
        if spinning { " spinning" } else { "" }
    ));
    let message = attribute(&panel, &format!("data-{label}"))?
        .replace("%d", detail)
        .replace("<code>%h</code>", detail);
    child(&panel, "p")?.set_text_content(Some(&message));
    visible(&child(&panel, ".button-row")?, choices)?;
    if choices {
        dialog.remove_attribute("data-busy")?;
    }
    present(dialog, "#progress")
}

fn finish(dialog: &Element, label: &str, detail: &str, reload: bool) -> Result<(), JsValue> {
    status(dialog, label, detail)?;
    let target = dialog.clone();
    later(number(dialog, "data-display"), move || {
        if reload {
            if let Ok(w) = window() {
                let _ = w.location().reload();
            }
        } else {
            let _ = target.remove_attribute("data-busy");
            let _ = close(&target);
        }
    })
}

fn capability(reply: &str) -> Option<String> {
    let data = JSON::parse(reply).ok()?;
    let token = Reflect::get(&data, &"token".into()).ok()?.as_string()?;
    (token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit())).then_some(token)
}

struct Confirmation {
    dialog: Element,
    token: Option<String>,
    deadline: f64,
}

#[derive(Debug, PartialEq, Eq)]
enum Probe {
    Continue,
    Applied,
    Uncertain,
    Unreachable,
}

fn outcome(checked: bool, expired: bool, was_expired: bool, code: u16) -> Probe {
    // Only a token-bearing confirmation can positively acknowledge a checked
    // apply. A missing record is also returned after expiry or a lost reply.
    if checked {
        match code {
            200 if !was_expired => Probe::Applied,
            204 => Probe::Uncertain,
            _ => Probe::Continue,
        }
    } else if expired {
        Probe::Unreachable
    } else if matches!(code, 200 | 204) {
        Probe::Applied
    } else {
        Probe::Continue
    }
}

impl Confirmation {
    fn probe(self) -> Result<(), JsValue> {
        let started = Date::now();
        let expired = started >= self.deadline;
        if self.token.is_none() && expired {
            return status(&self.dialog, "offline", "");
        }
        let token = if expired { None } else { self.token.as_deref() };
        // After the deadline a status check must not commit pending state.
        let body = token.map_or_else(String::new, |v| format!("token={v}"));
        let timeout = number(&self.dialog, "data-timeout") as u32;
        let recovery = self.dialog.clone();
        let result = post(
            "/cgi-bin/luci/admin/uci/confirm",
            &body,
            timeout,
            move |code, _| {
                let now = Date::now();
                let checked = self.token.is_some();
                match outcome(checked, now >= self.deadline, expired, code) {
                    Probe::Applied => {
                        let _ = finish(&self.dialog, "applied", "", true);
                    }
                    Probe::Uncertain => {
                        let _ = finish(&self.dialog, "uncertain", "", true);
                    }
                    Probe::Unreachable => {
                        let _ = status(&self.dialog, "offline", "");
                    }
                    Probe::Continue => {
                        if now >= self.deadline {
                            let n = number(&self.dialog, "data-rollback");
                            let _ = status(&self.dialog, "expired", &n.to_string());
                        }
                        let delay = (1000. - (now - started)).clamp(0., 1000.) as i32;
                        let _ = later(delay, move || {
                            let _ = self.probe();
                        });
                    }
                }
            },
        );
        if result.is_err() {
            status(&recovery, "offline", "")?;
        }
        result
    }
}

fn countdown(dialog: Element, deadline: f64) -> Result<(), JsValue> {
    if !dialog.has_attribute("data-confirming") {
        return Ok(());
    }
    let remaining = (deadline - Date::now()).max(0.);
    status(
        &dialog,
        "remaining",
        &((remaining / 1000.).floor() as u64).to_string(),
    )?;
    if remaining > 0. {
        later(1000, move || {
            let _ = countdown(dialog, deadline);
        })?;
    }
    Ok(())
}

fn parse_path(code: u16, body: &str) -> Option<Vec<String>> {
    if code != 200 {
        return None;
    }
    let data = JSON::parse(body).ok()?;
    if !js_sys::Array::is_array(&data) {
        return None;
    }
    let names: Vec<_> = js_sys::Array::from(&data)
        .iter()
        .map(|v| {
            v.as_string().filter(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
        })
        .collect::<Option<_>>()?;
    (!names.is_empty()).then_some(names)
}

// Never carry this result across user actions: routes can change while a
// dialog is open. No session IDs, addresses or destinations come from JS.
pub(super) fn inlet(
    token: &str,
    done: impl FnOnce(Option<Vec<String>>) + 'static,
) -> Result<(), JsValue> {
    let token = String::from(encode_uri_component(token));
    post(
        "/cgi-bin/luci/admin/network/network",
        &format!("peer=1&token={token}"),
        5000,
        move |code, body| done(parse_path(code, &body)),
    )
}

// Keep the name in the surrounding text run. An inline span changes
// glyph shaping near quotes. Only the emphasis is markup; neither the
// translation nor the interface name is parsed as HTML.
fn describe_path(warning: &Element, name: &str) -> Result<(), JsValue> {
    let paragraph = child(warning, "p")?;
    let template = attribute(&paragraph, "data-message")?;
    if let Some((before, rest)) = template.split_once("<strong>")
        && let Some((middle, end)) = rest.split_once("</strong>")
    {
        paragraph.set_text_content(Some(&before.replace("%h", name)));
        let emphasis = document()?.create_element("strong")?;
        emphasis.set_text_content(Some(&middle.replace("%h", name)));
        paragraph.append_child(&emphasis)?;
        paragraph.insert_adjacent_text("beforeend", &end.replace("%h", name))?;
    } else {
        paragraph.set_text_content(Some(&template.replace("%h", name)));
    }
    Ok(())
}

fn guarded(dialog: Element, action: Action) -> Result<(), JsValue> {
    if action != Action::Checked {
        return submit(dialog, action);
    }
    let Some(warning) = dialog.query_selector("#connectivity")? else {
        return submit(dialog, action);
    };
    if dialog.has_attribute("data-busy") {
        return Ok(());
    }
    let token = attribute(&dialog, "data-token")?;
    let candidates = attribute(&warning, "data-candidates")?;
    let fallback = candidates
        .split_ascii_whitespace()
        .next()
        .ok_or(JsValue::NULL)?;
    describe_path(&warning, fallback)?;
    dialog.set_attribute("data-busy", "")?;
    status(&dialog, "apply", "")?;
    let target = dialog.clone();
    if inlet(&token, move |names| {
        if !target.is_connected() || target.remove_attribute("data-busy").is_err() {
            return;
        }
        if let Some(names) = &names {
            let selected = names.iter().find(|name| {
                candidates
                    .split_ascii_whitespace()
                    .any(|s| s == name.as_str())
            });
            let Some(name) = selected else {
                let _ = submit(target, Action::Checked);
                return;
            };
            let _ = describe_path(&warning, name);
        }
        let _ = present(&target, "#connectivity");
    })
    .is_err()
    {
        dialog.remove_attribute("data-busy")?;
        present(&dialog, "#connectivity")?;
    }
    Ok(())
}

fn submit(dialog: Element, action: Action) -> Result<(), JsValue> {
    if dialog.has_attribute("data-busy") {
        return Ok(());
    }
    let token = attribute(&dialog, "data-token")?;
    dialog.set_attribute("data-busy", "")?;
    status(
        &dialog,
        if action == Action::Revert {
            "revert"
        } else {
            "apply"
        },
        "",
    )?;
    let target = dialog.clone();
    let request = post(
        action.path(),
        &format!("token={token}"),
        60_000,
        move |code, reply| {
            let checked = action == Action::Checked;
            let token = checked.then(|| capability(&reply)).flatten();
            match (action, code) {
                (Action::Revert, 200) => {
                    let _ = finish(&target, "reverted", "", true);
                }
                (Action::Checked, 204) => {
                    let _ = finish(&target, "none", "", false);
                }
                (Action::Checked, 200) if token.is_some() => {
                    let _ = start_confirmation(target, token);
                }
                (Action::Unchecked, 204) => {
                    let _ = start_confirmation(target, None);
                }
                _ => {
                    let label = if action == Action::Revert {
                        "failed"
                    } else {
                        "error"
                    };
                    let _ = finish(&target, label, &code.to_string(), true);
                }
            }
        },
    );
    if request.is_err() {
        status(&dialog, "offline", "")?;
    }
    request
}

fn start_confirmation(dialog: Element, token: Option<String>) -> Result<(), JsValue> {
    let deadline = Date::now() + f64::from(number(&dialog, "data-rollback")) * 1000.;
    let wait = number(&dialog, "data-holdoff").saturating_add(1000);
    dialog.set_attribute("data-confirming", "")?;
    countdown(dialog.clone(), deadline)?;
    later(wait, move || {
        let _ = Confirmation {
            dialog,
            token,
            deadline,
        }
        .probe();
    })
}

pub(super) fn highlight(drop: &Element, next: &Element) -> Result<(), JsValue> {
    if let Some(old) = drop.query_selector("ul.dropdown li.focus")? {
        old.class_list().remove_1("focus")?;
    }
    next.class_list().add_1("focus")?;
    next.dyn_ref::<HtmlElement>().ok_or(JsValue::NULL)?.focus()
}

// A touch dropdown occupies the lower half of the viewport. Animate the
// overlay itself: changing the scroll position of the page underneath would
// lose the user's place. Its scroll range can grow after a field is selected.
fn center_in_dialog(
    dialog: Element,
    menu: Element,
    start: f64,
    distance: f64,
    began: Option<f64>,
) -> Result<(), JsValue> {
    let next = Closure::<dyn FnMut(f64)>::once(move |now| {
        if !dialog.contains(Some(&menu)) {
            return;
        }
        let first = began.unwrap_or(now);
        let phase = ((now - first) / 100.).clamp(0., 1.);
        dialog.set_scroll_top((start + distance * phase).round() as i32);
        if phase < 1. {
            let _ = center_in_dialog(dialog, menu, start, distance, Some(first));
        }
    });
    window()?.request_animation_frame(next.as_ref().unchecked_ref())?;
    let _ = next.into_js_value();
    Ok(())
}

pub(super) fn open_dropdown(el: &Element) -> Result<(), JsValue> {
    if el.has_attribute("data-radio") {
        // The source combo uses the scroll owner's full bounds. A
        // scrolled document can have room below the last table row
        // even when the current viewport would flip it upwards.
        let body = document()?.body().ok_or(JsValue::NULL)?;
        return open_dropdown_in(el, Some(body.as_ref()));
    }
    // Arrow keys and pointer activation must use the same clipping bounds.
    open_dropdown_in(el, el.closest("[data-vlans]")?.as_ref())
}

// An overflow-clipped table has a smaller usable height than its outer
// modal. Placement must be relative to the same owner as scrolling.
fn open_dropdown_in(el: &Element, container: Option<&Element>) -> Result<(), JsValue> {
    let list = child(el, "ul")?.dyn_into::<HtmlElement>()?;
    let preview = list.clone_node_with_deep(true)?.dyn_into::<Element>()?;
    preview.set_class_name("preview");
    el.insert_before(&preview, list.next_sibling().as_ref())?;
    let rect = el.get_bounding_client_rect();
    el.set_attribute("open", "")?;
    if let Some(field) = el.closest(".cbi-value-field")? {
        field.class_list().add_1("cbi-dropdown-open")?;
    }
    list.set_class_name("dropdown");
    let style = list.style();
    let viewport = window()?;
    let height = viewport.inner_height()?.as_f64().unwrap_or_default();
    let matrix = container.filter(|pane| pane.has_attribute("data-vlans"));
    let (start, end) = if let Some(grid) = matrix {
        let clip = grid.get_bounding_client_rect();
        let left = clip.left().max(0.);
        let right = clip
            .right()
            .min(viewport.inner_width()?.as_f64().unwrap_or(clip.right()));
        style.set_property("max-width", &format!("{}px", (right - left).max(0.)))?;
        let width = list.get_bounding_client_rect().width();
        let x = rect.left().min(right - width).max(left);
        style.set_property("left", &format!("{}px", x - rect.left()))?;
        (clip.top().max(0.), clip.bottom().min(height))
    } else if let Some(pane) = container {
        let clip = pane.get_bounding_client_rect();
        (clip.top(), clip.bottom())
    } else {
        (0., height)
    };
    let below = (end - rect.bottom()).max(0.);
    let top = (rect.top() - start).max(0.);
    let size = format!("{}px", rect.height());
    let touch = matrix.is_none() && Reflect::has(&viewport, &"ontouchstart".into())?;
    let mut animating = false;
    if touch {
        let width = viewport.inner_width()?.as_f64().unwrap_or_default();
        style.set_property("top", &size)?;
        style.set_property("left", &format!("{}px", -rect.left()))?;
        style.set_property("right", &format!("{}px", rect.right() - width))?;
        style.set_property("max-height", &format!("{}px", height * 0.5))?;
        if let Some(dialog) = container.cloned().or(el.closest("#modal_overlay")?) {
            let start = f64::from(dialog.scroll_top());
            center_in_dialog(dialog, el.clone(), start, rect.top() - height * 0.5, None)?;
        }
    } else {
        // Measure the full list while its initial collapsed height is
        // laid out. Bootstrap animates the change, then focuses the row.
        style.set_property("max-height", "1px")?;
        let full = f64::from(list.scroll_height());
        let down = full <= below || below >= top;
        let mut available = if down { below } else { top };
        // If neither side fits, end the viewport at a complete option.
        // The last entry may be the taller custom-value input.
        let items = list.children();
        if full > available
            && let Some(row) = items.item(items.length().saturating_sub(2))
        {
            let step = row.get_bounding_client_rect().height();
            if step > 0. && available >= step {
                available -= available % step;
            }
        }
        style.set_property(if down { "top" } else { "bottom" }, &size)?;
        animating = available > 1.
            && viewport.get_computed_style(&list)?.is_some_and(|s| {
                s.get_property_value("transition-duration")
                    .is_ok_and(|d| d != "0s" && !d.is_empty())
                    && s.get_property_value("transition-property")
                        .is_ok_and(|p| matches!(p.as_str(), "max-height" | "all"))
            });
        style.set_property("max-height", &format!("{available}px"))?;
    }
    let entries = list.children();
    for i in 0..entries.length() {
        if let Some(entry) = entries.item(i)
            && !entry.has_attribute("unselectable")
        {
            entry.set_attribute("tabindex", "0")?;
        }
    }
    if let Some(end) = el.query_selector(":scope > div")? {
        end.set_attribute("tabindex", "0")?;
    }
    if let Some(selected) = list
        .query_selector("li[selected]")?
        .or(list.first_element_child())
        && let Ok(selected) = selected.dyn_into::<HtmlElement>()
    {
        if touch || animating {
            list.set_scroll_top((selected.offset_top() - selected.offset_height()).max(0));
            if touch {
                list.focus()?;
            } else {
                if container.is_some() {
                    // A matrix choice can be toggled before the opening
                    // transition ends. LuCI focuses the entry that was
                    // selected when it opened, not the newly toggled one.
                    selected.set_attribute("data-opening-selection", "")?;
                }
                list.set_attribute("data-focus-pending", "")?;
            }
        } else {
            focus_entry(&list, &selected)?;
        }
    }
    Ok(())
}

fn focus_entry(list: &HtmlElement, selected: &HtmlElement) -> Result<(), JsValue> {
    selected.class_list().add_1("focus")?;
    list.set_scroll_top(selected.offset_top() - list.offset_top());
    selected.focus()
}

fn finish_open(list: HtmlElement) -> Result<(), JsValue> {
    list.remove_attribute("data-focus-pending")?;
    if let Some(original) = list.query_selector("li[data-opening-selection]")? {
        original.remove_attribute("data-opening-selection")?;
        return focus_entry(&list, original.unchecked_ref());
    }
    if let Some(active) = document()?.active_element()
        && !list.is_same_node(Some(&active))
        && list.contains(Some(&active))
    {
        return Ok(());
    }
    if let Some(selected) = list
        .query_selector("li[selected]")?
        .or(list.first_element_child())
        && let Ok(row) = selected.dyn_into::<HtmlElement>()
    {
        focus_entry(&list, &row)?;
    }
    Ok(())
}

pub(super) fn collapse(el: &Element) -> Result<(), JsValue> {
    let list = child(el, "ul.dropdown")?;
    child(el, "ul.preview")?.remove();
    list.remove_attribute("data-focus-pending")?;
    list.remove_attribute("style")?;
    list.remove_attribute("class")?;
    let entries = list.children();
    for i in 0..entries.length() {
        if let Some(entry) = entries.item(i) {
            entry.remove_attribute("data-opening-selection")?;
            entry.remove_attribute("tabindex")?;
            entry.class_list().remove_1("focus")?;
        }
    }
    if let Some(end) = el.query_selector(":scope > div")? {
        end.remove_attribute("tabindex")?;
    }
    el.remove_attribute("open")?;
    if let Some(field) = el.closest(".cbi-value-field")? {
        field.class_list().remove_1("cbi-dropdown-open")?;
    }
    Ok(())
}

pub(super) fn fold(el: &Element) -> Result<(), JsValue> {
    collapse(el)?;
    el.dyn_ref::<HtmlElement>().ok_or(JsValue::NULL)?.focus()
}

pub(super) enum Choice {
    Toggle,
    Select(String),
    Run(String),
}

pub(super) fn choose(el: &Element, target: &Element) -> Result<Choice, JsValue> {
    if el.has_attribute("open") {
        let selected = target.closest("ul.dropdown li[data-value]")?;
        fold(el)?;
        if let Some(choice) = selected {
            let selection = attribute(&choice, "data-value")?;
            let old = child(el, "li[selected]")?;
            old.remove_attribute("selected")?;
            old.remove_attribute("display")?;
            choice.set_attribute("selected", "")?;
            choice.set_attribute("display", "0")?;
            if let Some(input) = el.query_selector("input[type=hidden]")? {
                input.set_attribute("value", &selection)?;
                Reflect::set(el, &"value".into(), &JsValue::from_str(&selection))?;
            }
            return Ok(Choice::Select(selection));
        }
        return Ok(Choice::Toggle);
    }
    if target.class_list().contains("open") {
        open_dropdown(el)?;
        return Ok(Choice::Toggle);
    }
    let selected = child(el, "li[selected]")?;
    attribute(&selected, "data-value").map(Choice::Run)
}

pub(super) fn combo(el: &Element, target: &Element) -> Result<Option<Action>, JsValue> {
    match choose(el, target)? {
        Choice::Toggle => {}
        Choice::Select(selection) => {
            let style = if selection == "1" {
                "negative"
            } else {
                "positive"
            };
            el.set_class_name(&format!(
                "cbi-dropdown btn cbi-button cbi-button-{style} important"
            ));
        }
        Choice::Run(value) => {
            return Ok(Some(if value == "1" {
                Action::Unchecked
            } else {
                Action::Checked
            }));
        }
    }
    Ok(None)
}

fn click(doc: &Document, target: &Element) -> Result<(), JsValue> {
    if let Some(dropdown) = doc.query_selector(".uci-dialog .cbi-dropdown[open]")?
        && !dropdown.contains(Some(target))
    {
        fold(&dropdown)?;
    }
    if target.closest("[data-indicator=uci-changes]")?.is_some() {
        let dialog = review(doc)?;
        present(&dialog, ".uci-dialog")?;
        // Do not jump past a long journal to focus the footer.
        let close = child(&dialog, ".uci-dialog [data-action=close]")?;
        if close.get_bounding_client_rect().bottom() <= f64::from(dialog.client_height()) {
            close.unchecked_ref::<HtmlElement>().focus()?;
        }
        return Ok(());
    }
    let Some(button) = target.closest("#modal_overlay [data-action]")? else {
        return Ok(());
    };
    let dialog = review(doc)?;
    match attribute(&button, "data-action")?.as_str() {
        "close" => close(&dialog),
        "apply" => match combo(&button, target)? {
            Some(action) => guarded(dialog, action),
            None => Ok(()),
        },
        "checked" => submit(dialog, Action::Checked),
        "unchecked" => submit(dialog, Action::Unchecked),
        "revert" => submit(dialog, Action::Revert),
        _ => Ok(()),
    }
}

pub(super) fn activate(doc: &Document) -> Result<(), JsValue> {
    if doc.get_element_by_id("indicators").is_none() {
        return Ok(());
    }
    // Do not steal focus from a user already editing a custom value.
    // Deferring focus also lets an open dropdown place its error tooltip
    // after the pointer has left the trigger.
    listen(doc, "transitionend", move |event| {
        if let Some(list) = event
            .target()
            .and_then(|e| e.dyn_into::<HtmlElement>().ok())
            && list.has_attribute("data-focus-pending")
        {
            let _ = finish_open(list);
        }
    })?;
    // Tab past the last entry folds the list and returns focus to its
    // owner. The next Tab leaves the control, as in LuCI's desktop menu.
    listen(doc, "focusin", move |event| {
        if let Some(el) = event.target().and_then(|t| t.dyn_into::<Element>().ok())
            && el.tag_name() == "DIV"
            && el.has_attribute("tabindex")
            && let Some(drop) = el.parent_element()
            && drop.class_list().contains("cbi-dropdown")
            && drop.has_attribute("open")
        {
            let _ = fold(&drop);
        }
    })?;
    let page = doc.clone();
    listen(doc, "click", move |ev| {
        if let Some(target) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) {
            let _ = click(&page, &target);
        }
    })?;
    let page = doc.clone();
    listen(doc, "keydown", move |ev| {
        let Some(key) = ev.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if key.default_prevented() {
            return;
        }
        let Ok(dialog) = review(&page) else {
            return;
        };
        if let Ok(Some(dropdown)) = dialog.query_selector(".cbi-dropdown[open]") {
            // Field menus have their own variable-length keyboard handler.
            // The two positions below belong to the apply menu only.
            if dropdown
                .closest(".interface-modal,[aria-labelledby=instance-title]")
                .ok()
                .flatten()
                .is_some()
                && key.key() != "Escape"
            {
                return;
            }
            match key.key().as_str() {
                "Escape" => {
                    ev.prevent_default();
                    let _ = fold(&dropdown);
                }
                "ArrowUp" | "ArrowDown" => {
                    ev.prevent_default();
                    let index = if key.key() == "ArrowUp" { 1 } else { 2 };
                    if let Ok(entry) =
                        child(&dropdown, &format!("ul.dropdown li:nth-child({index})"))
                    {
                        let _ = highlight(&dropdown, &entry);
                    }
                }
                " " | "Enter" => {
                    ev.prevent_default();
                    if let Some(active) = page.active_element() {
                        let _ = click(&page, &active);
                    }
                }
                _ => {}
            }
            return;
        }
        if key.key() == "ArrowDown"
            && let Some(node) = page.active_element()
            && node.get_attribute("data-action").as_deref() == Some("apply")
        {
            ev.prevent_default();
            let _ = open_dropdown(&node);
        } else if key.key() == "Escape" {
            // Some panels own polling and must run their dismiss handler.
            if let Ok(Some(button)) =
                dialog.query_selector("button[data-dismiss-on-escape]:enabled")
                && let Some(control) = button.dyn_ref::<HtmlElement>()
                && control.offset_height() > 0
                && !dialog.has_attribute("data-busy")
            {
                ev.prevent_default();
                control.click();
            } else {
                let _ = close(&dialog);
            }
        } else if matches!(key.key().as_str(), " " | "Enter")
            && let Some(node) = page.active_element()
            && node.get_attribute("data-action").as_deref() == Some("apply")
        {
            ev.prevent_default();
            let _ = click(&page, &node);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirmation_requires_positive_evidence_even_across_deadline() {
        for (expired, started_late) in [(false, false), (true, false), (true, true)] {
            assert_eq!(outcome(true, expired, started_late, 204), Probe::Uncertain);
        }
        assert_eq!(outcome(true, false, false, 200), Probe::Applied);
        assert_eq!(outcome(true, true, false, 200), Probe::Applied);
        assert_eq!(outcome(true, true, true, 200), Probe::Continue);
        assert_eq!(outcome(false, false, false, 204), Probe::Applied);
        assert_eq!(outcome(false, true, true, 204), Probe::Unreachable);
        assert_eq!(outcome(true, false, false, 403), Probe::Continue);
    }
}
