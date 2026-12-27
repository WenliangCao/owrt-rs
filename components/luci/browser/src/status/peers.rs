//! Interaction state for the overview's topology and client views. All data
//! is already in the authenticated snapshot. Refresh only reapplies local UI
//! state and never performs a request.

use std::{cell::RefCell, collections::BTreeMap};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Element, Event, EventTarget, HtmlElement, HtmlInputElement, KeyboardEvent, Window};

#[derive(Clone)]
struct State {
    active: String,
    topology_query: String,
    clients_query: String,
    topology_filter: String,
    clients_filter: String,
    selected: Option<String>,
    drawer_open: bool,
    focus: Option<String>,
    window_scroll: f64,
    topology_scroll_left: f64,
    topology_scroll_top: f64,
    drawer_scroll_top: f64,
    topology_zoom: f64,
    folds: BTreeMap<String, bool>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            active: "topology".into(),
            topology_query: String::new(),
            clients_query: String::new(),
            topology_filter: "all".into(),
            clients_filter: "all".into(),
            selected: None,
            drawer_open: false,
            focus: None,
            window_scroll: 0.,
            topology_scroll_left: 0.,
            topology_scroll_top: 0.,
            drawer_scroll_top: 0.,
            topology_zoom: 1.,
            folds: BTreeMap::new(),
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn snapshot() -> State {
    STATE.with(|state| state.borrow().clone())
}

fn update(change: impl FnOnce(&mut State)) {
    STATE.with(|state| change(&mut state.borrow_mut()));
}

fn listen(
    target: &EventTarget,
    name: &str,
    capture: bool,
    callback: impl Fn(Event) + 'static,
) -> Result<(), JsValue> {
    let callback = Closure::<dyn FnMut(Event)>::new(callback);
    target.add_event_listener_with_callback_and_bool(
        name,
        callback.as_ref().unchecked_ref(),
        capture,
    )?;
    let _ = callback.into_js_value();
    Ok(())
}

fn drawer_open() -> bool {
    STATE.with(|state| state.borrow().drawer_open)
}

fn normalize_filter(value: &str) -> &str {
    if value.is_empty() { "all" } else { value }
}

fn zoom_level(current: f64, action: &str) -> f64 {
    let current = if (0.6..=1.5).contains(&current) {
        current
    } else {
        1.
    };
    match action {
        "in" => (current + 0.1).min(1.5),
        "out" => (current - 0.1).max(0.6),
        "reset" => 1.,
        _ => current,
    }
}

fn tab_from_hash(hash: &str) -> Option<&'static str> {
    match hash {
        "#topology" => Some("topology"),
        "#clients" => Some("clients"),
        _ => None,
    }
}

fn set_hidden(node: &Element, hidden: bool) -> Result<(), JsValue> {
    if hidden {
        node.set_attribute("hidden", "")
    } else {
        node.remove_attribute("hidden")
    }
}

fn attribute(node: &Element, name: &str) -> String {
    node.get_attribute(name).unwrap_or_default()
}

fn find_by_attribute(
    view: &Element,
    selector: &str,
    attribute_name: &str,
    value: &str,
) -> Result<Option<Element>, JsValue> {
    let nodes = view.query_selector_all(selector)?;
    for index in 0..nodes.length() {
        let Some(node) = nodes.item(index) else {
            continue;
        };
        let node: Element = node.dyn_into()?;
        if node.get_attribute(attribute_name).as_deref() == Some(value) {
            return Ok(Some(node));
        }
    }
    Ok(None)
}

fn apply_tab(view: &Element, tab: &str) -> Result<(), JsValue> {
    if let Some(doc) = view.owner_document() {
        let links = doc.query_selector_all("#rail a")?;
        for idx in 0..links.length() {
            if let Some(link) = links.item(idx).and_then(|n| n.dyn_into::<Element>().ok()) {
                if attribute(&link, "data-network-tab") == tab {
                    link.set_attribute("aria-current", "page")?;
                    if let Some(title) = doc.query_selector("#modules a")? {
                        title.set_text_content(link.get_attribute("aria-label").as_deref());
                        title.set_attribute("href", &attribute(&link, "href"))?;
                    }
                } else {
                    link.remove_attribute("aria-current")?;
                }
            }
        }
    }
    let panels = view.query_selector_all("[data-peers-panel]")?;
    for index in 0..panels.length() {
        let Some(node) = panels.item(index) else {
            continue;
        };
        let node: Element = node.dyn_into()?;
        set_hidden(&node, attribute(&node, "data-peers-panel") != tab)?;
    }
    Ok(())
}

fn apply_inputs(view: &Element, state: &State) -> Result<(), JsValue> {
    let inputs = view.query_selector_all("input[data-peer-search]")?;
    for index in 0..inputs.length() {
        let Some(node) = inputs.item(index) else {
            continue;
        };
        let node: HtmlInputElement = node.dyn_into()?;
        let value = match attribute(&node, "data-peer-search").as_str() {
            "topology" => &state.topology_query,
            "clients" => &state.clients_query,
            _ => continue,
        };
        node.set_value(value);
    }
    Ok(())
}

fn apply_filters(view: &Element, state: &State) -> Result<(), JsValue> {
    let topology_filter = normalize_filter(&state.topology_filter);
    let filters = view.query_selector_all("[data-peer-filter]")?;
    for index in 0..filters.length() {
        let Some(node) = filters.item(index) else {
            continue;
        };
        let node: Element = node.dyn_into()?;
        let pressed = attribute(&node, "data-peer-filter") == topology_filter;
        node.set_attribute("aria-pressed", if pressed { "true" } else { "false" })?;
    }
    let clients_filter = normalize_filter(&state.clients_filter);
    let filters = view.query_selector_all("[data-client-filter]")?;
    for index in 0..filters.length() {
        let Some(node) = filters.item(index) else {
            continue;
        };
        let node: Element = node.dyn_into()?;
        let pressed = attribute(&node, "data-client-filter") == clients_filter;
        node.set_attribute("aria-pressed", if pressed { "true" } else { "false" })?;
    }
    Ok(())
}

fn apply_folds(view: &Element, state: &State) -> Result<(), JsValue> {
    let details = view.query_selector_all("details[data-peer-fold]")?;
    for index in 0..details.length() {
        let Some(node) = details.item(index) else {
            continue;
        };
        let node: Element = node.dyn_into()?;
        let Some(name) = node.get_attribute("data-peer-fold") else {
            continue;
        };
        let Some(open) = state.folds.get(&name) else {
            continue;
        };
        if *open {
            node.set_attribute("open", "")?;
        } else {
            node.remove_attribute("open")?;
        }
    }
    let branches = view.query_selector_all("[data-peer-branch-fold]")?;
    for index in 0..branches.length() {
        let Some(node) = branches.item(index) else {
            continue;
        };
        let node: Element = node.dyn_into()?;
        let Some(name) = node.get_attribute("data-peer-branch-fold") else {
            continue;
        };
        let open = state.folds.get(&name).copied().unwrap_or(true);
        set_branch_open(&node, open)?;
    }
    Ok(())
}

fn set_branch_open(branch: &Element, open: bool) -> Result<(), JsValue> {
    if open {
        branch.remove_attribute("data-collapsed")?;
    } else {
        branch.set_attribute("data-collapsed", "")?;
    }
    if let Some(toggle) = branch.query_selector("[data-topology-toggle]")? {
        toggle.set_attribute("aria-expanded", if open { "true" } else { "false" })?;
        let label = if open {
            "data-peer-collapse-label"
        } else {
            "data-peer-expand-label"
        };
        if let Some(value) = toggle.get_attribute(label) {
            toggle.set_attribute("aria-label", &value)?;
        }
    }
    Ok(())
}

fn apply_topology(view: &Element, state: &State) -> Result<(), JsValue> {
    let query = state.topology_query.trim().to_lowercase();
    let filter = normalize_filter(&state.topology_filter);
    let searching = !query.is_empty() || filter != "all";
    let branches = view.query_selector_all("[data-topology-branch]")?;
    let mut visible_nodes = 0_usize;
    let mut visible_branches = 0_usize;
    for index in 0..branches.length() {
        let Some(branch) = branches.item(index) else {
            continue;
        };
        let branch: Element = branch.dyn_into()?;
        let branch_search = attribute(&branch, "data-search");
        let branch_match = query.is_empty() || branch_search.contains(&query);
        let leaves = branch.query_selector_all("[data-peer-leaf]")?;
        let mut any_leaf = false;
        for leaf_index in 0..leaves.length() {
            let Some(leaf) = leaves.item(leaf_index) else {
                continue;
            };
            let leaf: Element = leaf.dyn_into()?;
            let kind = attribute(&leaf, "data-peer-kind");
            let kind_match = filter == "all" || kind == filter;
            let search = attribute(&leaf, "data-peer-search");
            let search_match = branch_match || query.is_empty() || search.contains(&query);
            let show = kind_match && search_match;
            set_hidden(&leaf, !show)?;
            if show {
                any_leaf = true;
                visible_nodes += 1;
            }
        }
        set_hidden(&branch, !any_leaf)?;
        if any_leaf {
            let open = searching
                || branch
                    .get_attribute("data-peer-branch-fold")
                    .and_then(|name| state.folds.get(&name))
                    .copied()
                    .unwrap_or(true);
            set_branch_open(&branch, open)?;
            visible_branches += 1;
        }
    }
    let roots = view.query_selector_all("[data-peer-kind=router]")?;
    for index in 0..roots.length() {
        if let Some(root) = roots.item(index) {
            let root: Element = root.dyn_into()?;
            set_hidden(&root, visible_branches == 0)?;
        }
    }
    if let Some(empty) = view.query_selector("[data-topology-empty]")? {
        set_hidden(&empty, visible_branches > 0)?;
    }
    if let Some(count) = view.query_selector("[data-topology-visible]")? {
        count.set_text_content(Some(&visible_nodes.to_string()));
    }
    Ok(())
}

fn apply_clients(view: &Element, state: &State) -> Result<(), JsValue> {
    let query = state.clients_query.trim().to_lowercase();
    let filter = normalize_filter(&state.clients_filter);
    let rows = view.query_selector_all("[data-peer-row]")?;
    let total = rows.length() as usize;
    let mut visible = 0_usize;
    for index in 0..rows.length() {
        let Some(row) = rows.item(index) else {
            continue;
        };
        let row: Element = row.dyn_into()?;
        let family = attribute(&row, "data-peer-family").to_lowercase();
        let family_match = match filter {
            "v4" => family.contains("v4"),
            "v6" => family.contains("v6"),
            _ => true,
        };
        let search = attribute(&row, "data-peer-search");
        let show = family_match && (query.is_empty() || search.contains(&query));
        set_hidden(&row, !show)?;
        if show {
            visible += 1;
        }
    }
    if let Some(empty) = view.query_selector("[data-client-no-data]")? {
        set_hidden(&empty, total > 0)?;
    }
    if let Some(empty) = view.query_selector("[data-client-no-results]")? {
        set_hidden(&empty, !(total > 0 && visible == 0))?;
    }
    if let Some(count) = view.query_selector("[data-client-visible]")? {
        count.set_text_content(Some(&visible.to_string()));
    }
    Ok(())
}

fn apply_zoom(view: &Element, zoom: f64) -> Result<(), JsValue> {
    let zoom = zoom_level(zoom, "");
    if let Some(canvas) = view.query_selector("[data-topology-canvas]")?
        && let Ok(canvas) = canvas.dyn_into::<HtmlElement>()
    {
        canvas.style().set_property("zoom", &format!("{zoom:.2}"))?;
    }
    Ok(())
}

fn trap_drawer_focus(view: &Element, event: &KeyboardEvent) -> Result<(), JsValue> {
    let Some(drawer) = view.query_selector("[data-peer-drawer]")? else {
        return Ok(());
    };
    let Some(first) = drawer.query_selector("[data-peer-focus=drawer-close]")? else {
        return Ok(());
    };
    let last = drawer
        .query_selector("[data-peer-focus=drawer-reserve]")?
        .filter(|node| !node.has_attribute("hidden"))
        .unwrap_or_else(|| first.clone());
    let active = view.owner_document().and_then(|doc| doc.active_element());
    let shift = event.shift_key();
    let inside = active.as_ref() == Some(&first) || active.as_ref() == Some(&last);
    let edge = if shift {
        active.as_ref() == Some(&first)
    } else {
        active.as_ref() == Some(&last)
    };
    if !inside || edge {
        event.prevent_default();
        let target = if shift { last } else { first };
        if let Ok(target) = target.dyn_into::<HtmlElement>() {
            let _ = target.focus();
        }
    }
    Ok(())
}

fn mark_selected(view: &Element, selected: Option<&str>) -> Result<(), JsValue> {
    let nodes = view.query_selector_all("[data-peer-key],[data-peer-open]")?;
    for index in 0..nodes.length() {
        let Some(node) = nodes.item(index) else {
            continue;
        };
        let node: Element = node.dyn_into()?;
        let owner = if node.has_attribute("data-peer-key") {
            Some(node.clone())
        } else {
            node.closest("[data-peer-key]")?
        };
        let is_selected = owner
            .as_ref()
            .and_then(|owner| owner.get_attribute("data-peer-key"))
            .is_some_and(|key| selected == Some(key.as_str()));
        if is_selected {
            node.set_attribute("data-selected", "true")?;
        } else {
            node.remove_attribute("data-selected")?;
        }
        if node.has_attribute("data-peer-open") || node.has_attribute("data-peer-node") {
            node.set_attribute("aria-expanded", if is_selected { "true" } else { "false" })?;
        }
    }
    Ok(())
}

fn populate_drawer(node: &Element, drawer: &Element) -> Result<(), JsValue> {
    for (selector, source) in [
        ("[data-peer-drawer-kind]", "data-peer-kind-label"),
        ("[data-peer-drawer-title]", "data-peer-name"),
        ("[data-peer-drawer-subtitle]", "data-peer-subtitle"),
        ("[data-peer-drawer-note]", "data-peer-note"),
    ] {
        if let Some(target) = drawer.query_selector(selector)? {
            target.set_text_content(node.get_attribute(source).as_deref());
        }
    }
    let details = drawer.query_selector_all("[data-peer-detail]")?;
    for index in 0..details.length() {
        let Some(row) = details.item(index) else {
            continue;
        };
        let row: Element = row.dyn_into()?;
        let key = attribute(&row, "data-peer-detail");
        let value = node
            .get_attribute(&format!("data-peer-{key}"))
            .unwrap_or_default();
        if let Some(value_node) = row.query_selector("dd")? {
            value_node.set_text_content(Some(&value));
        }
        set_hidden(&row, value.is_empty())?;
    }
    if let Some(link) = drawer.query_selector("[data-peer-reserve-link]")? {
        set_hidden(
            &link,
            node.get_attribute("data-peer-reserve").as_deref() != Some("true"),
        )?;
    }
    Ok(())
}

fn open_node(view: &Element, node: &Element, move_focus: bool) -> Result<(), JsValue> {
    let Some(key) = node.get_attribute("data-peer-key") else {
        return Ok(());
    };
    let Some(drawer) = view.query_selector("[data-peer-drawer]")? else {
        return Ok(());
    };
    let source = if node.has_attribute("data-peer-name") {
        node.clone()
    } else {
        find_by_attribute(
            view,
            "[data-peer-name][data-peer-key]",
            "data-peer-key",
            &key,
        )?
        .unwrap_or_else(|| node.clone())
    };
    populate_drawer(&source, &drawer)?;
    set_hidden(&drawer, false)?;
    if let Some(scrim) = view.query_selector(".hl-peer-scrim")? {
        set_hidden(&scrim, false)?;
    }
    update(|state| {
        state.selected = Some(key.clone());
        state.drawer_open = true;
        if move_focus {
            state.focus = Some("drawer-close".into());
            state.drawer_scroll_top = 0.;
        }
    });
    if move_focus
        && let Some(body) = drawer.query_selector("[data-peer-scroll=drawer]")?
        && let Ok(body) = body.dyn_into::<HtmlElement>()
    {
        body.set_scroll_top(0);
    }
    mark_selected(view, Some(&key))?;
    if move_focus
        && let Some(close) = drawer.query_selector("[data-peer-focus=drawer-close]")?
        && let Ok(close) = close.dyn_into::<HtmlElement>()
    {
        let _ = close.focus();
    }
    Ok(())
}

fn focus_selected_trigger(view: &Element, key: &str, active: &str) -> Result<(), JsValue> {
    let selector = format!(r#"[data-peers-panel="{active}"] [data-peer-key]"#);
    let Some(node) = find_by_attribute(view, &selector, "data-peer-key", key)? else {
        return Ok(());
    };
    let target = if node.has_attribute("data-peer-node") {
        node
    } else if let Some(button) = node.query_selector("[data-peer-open]")? {
        button
    } else {
        node
    };
    if let Ok(target) = target.dyn_into::<HtmlElement>() {
        let _ = target.focus();
    }
    Ok(())
}

fn close_drawer(view: &Element) -> Result<(), JsValue> {
    let state = snapshot();
    let key = state.selected.clone();
    update(|state| {
        state.selected = None;
        state.drawer_open = false;
        state.focus = None;
        state.drawer_scroll_top = 0.;
    });
    if let Some(drawer) = view.query_selector("[data-peer-drawer]")? {
        set_hidden(&drawer, true)?;
    }
    if let Some(scrim) = view.query_selector(".hl-peer-scrim")? {
        set_hidden(&scrim, true)?;
    }
    if let Some(body) = view.query_selector("[data-peer-scroll=drawer]")?
        && let Ok(body) = body.dyn_into::<HtmlElement>()
    {
        body.set_scroll_top(0);
    }
    mark_selected(view, None)?;
    if let Some(key) = key {
        focus_selected_trigger(view, &key, &state.active)?;
    }
    Ok(())
}

fn apply_focus(view: &Element, state: &State) -> Result<(), JsValue> {
    let Some(key) = state.focus.as_deref() else {
        return Ok(());
    };
    if let Some(target) = find_by_attribute(view, "[data-peer-focus]", "data-peer-focus", key)?
        && let Ok(target) = target.dyn_into::<HtmlElement>()
    {
        let _ = target.focus();
    }
    Ok(())
}

fn restore_scroll(view: &Element, state: &State) -> Result<(), JsValue> {
    if let Some(window) = web_sys::window() {
        let _ = window.scroll_to_with_x_and_y(0., state.window_scroll);
    }
    if let Some(topology) = view.query_selector("[data-peer-scroll=topology]")?
        && let Ok(topology) = topology.dyn_into::<HtmlElement>()
    {
        topology.set_scroll_left(state.topology_scroll_left.round() as i32);
        topology.set_scroll_top(state.topology_scroll_top.round() as i32);
    }
    if let Some(drawer) = view.query_selector("[data-peer-scroll=drawer]")?
        && let Ok(drawer) = drawer.dyn_into::<HtmlElement>()
    {
        drawer.set_scroll_top(state.drawer_scroll_top.round() as i32);
    }
    Ok(())
}

fn handle_click(view: &Element, target: &Element) -> Result<(), JsValue> {
    if target.closest("[data-peer-close]")?.is_some() {
        return close_drawer(view);
    }
    if target.closest("[data-peer-reserve-link]")?.is_some() {
        return close_drawer(view);
    }
    if let Some(button) = target.closest("[data-topology-toggle]")?
        && let Some(branch) = button.closest("[data-peer-branch-fold]")?
        && let Some(name) = branch.get_attribute("data-peer-branch-fold")
    {
        let open = branch.has_attribute("data-collapsed");
        update(|state| {
            state.folds.insert(name, open);
        });
        let state = snapshot();
        apply_folds(view, &state)?;
        apply_topology(view, &state)?;
        return Ok(());
    }
    if let Some(button) = target.closest("[data-topology-zoom]")? {
        let action = attribute(&button, "data-topology-zoom");
        let state = snapshot();
        let zoom = zoom_level(state.topology_zoom, &action);
        update(|state| state.topology_zoom = zoom);
        apply_zoom(view, zoom)?;
        if action == "reset" {
            if let Some(scroll) = view.query_selector("[data-peer-scroll=topology]")?
                && let Ok(scroll) = scroll.dyn_into::<HtmlElement>()
            {
                scroll.set_scroll_left(0);
                scroll.set_scroll_top(0);
            }
            update(|state| {
                state.topology_scroll_left = 0.;
                state.topology_scroll_top = 0.;
            });
        }
        return Ok(());
    }
    if let Some(button) = target.closest("[data-peer-filter]")? {
        let value = attribute(&button, "data-peer-filter");
        update(|state| state.topology_filter = value);
        let state = snapshot();
        apply_filters(view, &state)?;
        apply_topology(view, &state)?;
        return Ok(());
    }
    if let Some(button) = target.closest("[data-client-filter]")? {
        let value = attribute(&button, "data-client-filter");
        update(|state| state.clients_filter = value);
        let state = snapshot();
        apply_filters(view, &state)?;
        apply_clients(view, &state)?;
        return Ok(());
    }
    if let Some(summary) = target.closest("summary")?
        && let Some(details) = summary.closest("details")?
        && let Some(name) = details.get_attribute("data-peer-fold")
    {
        let next = !details.has_attribute("open");
        update(|state| {
            state.folds.insert(name, next);
        });
        return Ok(());
    }
    if let Some(open) = target.closest("[data-peer-open]")? {
        let node = if open.has_attribute("data-peer-key") {
            Some(open.clone())
        } else {
            open.closest("[data-peer-key]")?
        };
        if let Some(node) = node {
            return open_node(view, &node, true);
        }
        return Ok(());
    }
    if let Some(row) = target.closest("[data-peer-row]")?
        && target.closest("a,button,input,summary")?.is_none()
    {
        return open_node(view, &row, true);
    }
    if let Some(node) = target.closest("[data-peer-node]")? {
        return open_node(view, &node, true);
    }
    Ok(())
}

fn handle_input(view: &Element, target: &Element) -> Result<(), JsValue> {
    let Ok(input) = target.clone().dyn_into::<HtmlInputElement>() else {
        return Ok(());
    };
    match attribute(&input, "data-peer-search").as_str() {
        "topology" => {
            update(|state| state.topology_query = input.value());
            let state = snapshot();
            apply_topology(view, &state)?;
        }
        "clients" => {
            update(|state| state.clients_query = input.value());
            let state = snapshot();
            apply_clients(view, &state)?;
        }
        _ => {}
    }
    Ok(())
}

fn handle_focus(target: &Element) -> Result<(), JsValue> {
    if let Some(focus) = target
        .closest("[data-peer-focus]")?
        .and_then(|node| node.get_attribute("data-peer-focus"))
    {
        update(|state| state.focus = Some(focus));
    }
    Ok(())
}

pub fn refresh(view: &Element) -> Result<(), JsValue> {
    let mut state = snapshot();
    if let Some(window) = web_sys::window()
        && let Ok(hash) = window.location().hash()
        && let Some(tab) = tab_from_hash(&hash)
    {
        state.active = tab.into();
    }
    if state.active.is_empty() {
        state.active = "topology".into();
    }
    if state.topology_filter.is_empty() {
        state.topology_filter = "all".into();
    }
    if state.clients_filter.is_empty() {
        state.clients_filter = "all".into();
    }
    update(|stored| {
        stored.active = state.active.clone();
        stored.topology_filter = state.topology_filter.clone();
        stored.clients_filter = state.clients_filter.clone();
    });
    apply_tab(view, &state.active)?;
    apply_inputs(view, &state)?;
    apply_filters(view, &state)?;
    apply_folds(view, &state)?;
    apply_topology(view, &state)?;
    apply_clients(view, &state)?;
    apply_zoom(view, state.topology_zoom)?;
    mark_selected(view, state.selected.as_deref())?;
    if state.drawer_open
        && let Some(key) = state.selected.as_deref()
        && let Some(node) = find_by_attribute(view, "[data-peer-key]", "data-peer-key", key)?
    {
        open_node(view, &node, false)?;
    } else if !state.drawer_open {
        if let Some(drawer) = view.query_selector("[data-peer-drawer]")? {
            set_hidden(&drawer, true)?;
        }
        if let Some(scrim) = view.query_selector(".hl-peer-scrim")? {
            set_hidden(&scrim, true)?;
        }
    } else {
        close_drawer(view)?;
    }
    let state = snapshot();
    apply_focus(view, &state)?;
    restore_scroll(view, &state)
}

pub fn activate(window: &Window, view: &Element) -> Result<(), JsValue> {
    if view.has_attribute("data-peers-active") {
        return refresh(view);
    }
    view.set_attribute("data-peers-active", "")?;
    update(|state| state.window_scroll = window.scroll_y().unwrap_or(0.0));

    let owner = view.clone();
    listen(view, "click", false, move |event| {
        if let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        {
            let _ = handle_click(&owner, &target);
        }
    })?;
    let owner = view.clone();
    listen(view, "input", false, move |event| {
        if let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        {
            let _ = handle_input(&owner, &target);
        }
    })?;
    listen(view, "focusin", false, move |event| {
        if let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        {
            let _ = handle_focus(&target);
        }
    })?;
    let owner_hash = view.clone();
    let hash_window = window.clone();
    listen(window, "hashchange", false, move |_| {
        let hash = hash_window.location().hash().unwrap_or_default();
        if let Some(tab) = tab_from_hash(&hash) {
            update(|state| state.active = tab.into());
            let _ = apply_tab(&owner_hash, tab);
        }
    })?;
    let scroll_window = window.clone();
    listen(window, "scroll", false, move |_| {
        let top = scroll_window.scroll_y().unwrap_or(0.0);
        update(|state| state.window_scroll = top);
    })?;
    listen(view, "scroll", true, move |event| {
        let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<HtmlElement>().ok())
        else {
            return;
        };
        match attribute(&target, "data-peer-scroll").as_str() {
            "topology" => update(|state| {
                state.topology_scroll_left = f64::from(target.scroll_left());
                state.topology_scroll_top = f64::from(target.scroll_top());
            }),
            "drawer" => update(|state| {
                state.drawer_scroll_top = f64::from(target.scroll_top());
            }),
            _ => {}
        }
    })?;
    let focus_view = view.clone();
    listen(window, "focusin", false, move |event| {
        let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        else {
            return;
        };
        if !focus_view.contains(Some(&target))
            && target
                .matches("a,button,input,select,textarea,summary,[tabindex]")
                .unwrap_or(false)
        {
            update(|state| state.focus = None);
        }
    })?;
    let key_view = view.clone();
    listen(window, "keydown", false, move |event| {
        let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if !drawer_open() {
            return;
        }
        if key.key() == "Escape" {
            key.prevent_default();
            let _ = close_drawer(&key_view);
        } else if key.key() == "Tab" {
            let _ = trap_drawer_focus(&key_view, key);
        }
    })?;
    refresh(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_state_uses_all_filters_and_unit_zoom() {
        let state = State::default();
        assert_eq!(state.active, "topology");
        assert_eq!(state.topology_filter, "all");
        assert_eq!(state.clients_filter, "all");
        assert_eq!(state.topology_zoom, 1.);
        assert!(!state.drawer_open);
    }

    #[test]
    fn empty_filters_fall_back_to_all() {
        assert_eq!(normalize_filter(""), "all");
        assert_eq!(normalize_filter("client"), "client");
    }

    #[test]
    fn zoom_steps_are_bounded_and_reset() {
        assert_eq!(zoom_level(1., "in"), 1.1);
        assert_eq!(zoom_level(1.5, "in"), 1.5);
        assert_eq!(zoom_level(0.6, "out"), 0.6);
        assert_eq!(zoom_level(1.4, "reset"), 1.);
        assert_eq!(zoom_level(f64::NAN, "in"), 1.1);
    }

    #[test]
    fn only_the_two_view_anchors_select_a_panel() {
        assert_eq!(tab_from_hash("#topology"), Some("topology"));
        assert_eq!(tab_from_hash("#clients"), Some("clients"));
        assert_eq!(tab_from_hash("#dhcp-leases"), None);
        assert_eq!(tab_from_hash(""), None);
    }
}
