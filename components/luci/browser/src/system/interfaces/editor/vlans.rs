//! The bridge matrix is one edit. Removing a row records a tombstone;
//! adding one, changing ports or moving a PVID only changes this dialog.
use super::{Value, attr, child, choices, dialog, items, value, widgets};
use crate::check::device::{Membership, problem};
use js_sys::{Array, JSON};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement};

fn template(table: &Element, key: &str) -> Result<String, JsValue> {
    Ok(child(table, &format!("template[data-{key}]"))?.inner_html())
}

fn ports(grid: &Element) -> Result<Vec<Element>, JsValue> {
    items(grid, "thead tr:first-child th[data-port]")
}

fn checked(panel: &Element) -> Result<Vec<String>, JsValue> {
    let menu = child(panel, "[data-name='ifname_multi-bridge'] .cbi-dropdown")?;
    Ok(Value(choices::read(&menu)?)
        .items()
        .map(|v| v.raw())
        .collect())
}

fn head(grid: &Element, name: &str, status: Option<&Value>) -> Result<(), JsValue> {
    let carrier = status.and_then(|s| s.get("carrier").0.as_bool());
    let icon = status
        .map(|s| s.get("icon").raw())
        .unwrap_or_else(|| "ethernet".to_owned());
    let state = status
        .map(|s| s.get("status").raw())
        .unwrap_or(attr(grid, "data-unknown")?);
    for (index, row) in items(grid, "thead tr")?.iter().enumerate() {
        let action = child(row, "th:last-child")?;
        action.insert_adjacent_html("beforebegin",r#"<th class="th cbi-section-table-cell left middle"><span class="ifacebadge"><img class="middle"></span></th>"#)?;
        let th = action.previous_element_sibling().ok_or(JsValue::NULL)?;
        th.set_attribute("data-port", name)?;
        let badge = child(&th, "span")?;
        badge.set_attribute("data-device", name)?;
        let image = if index == 0 {
            badge.set_attribute("style", "font-weight:normal")?;
            badge.class_list().add_1("port-status-device")?;
            format!(
                "{icon}{}",
                if carrier == Some(false) {
                    "_disabled"
                } else {
                    ""
                }
            )
        } else {
            badge.class_list().add_1("port-status-link")?;
            if let Some(s) = status {
                let title = s.get("title").raw();
                if !title.is_empty() {
                    badge.set_attribute("data-tooltip", &title)?;
                }
            }
            match carrier {
                Some(true) => "port_up",
                Some(false) => "port_down",
                None => "ethernet",
            }
            .to_owned()
        };
        child(&badge, "img")?
            .set_attribute("src", &format!("/luci-static/resources/icons/{image}.svg"))?;
        // The separator is its own text run in the original badge. Joining
        // it to the label changes desktop glyph shaping even though both
        // textContent and serialized markup are identical.
        badge.insert_adjacent_text("beforeend", "\n")?;
        badge.insert_adjacent_text("beforeend", if index == 0 { name } else { &state })?;
    }
    Ok(())
}

fn set(menu: &Element, mode: Membership) -> Result<(), JsValue> {
    // The generic picker skips disabled entries. Re-enable PVID while
    // updating it, then disable it again for non-members.
    let star = child(menu, "ul:not(.preview) li[data-value='*']")?;
    star.remove_attribute("unselectable")?;
    let values = mode
        .key()
        .chars()
        .map(|ch| JsValue::from(ch.to_string()))
        .collect::<Array>();
    choices::fill(menu, &Value(values.into()))?;
    if mode == Membership::Absent {
        star.set_attribute("unselectable", "")?;
        star.remove_attribute("tabindex")?;
    } else if menu.has_attribute("open") {
        // The port may have joined this VLAN without closing the menu.
        star.set_attribute("tabindex", "0")?;
    }
    dialog::set(
        &child(&star, "input")?,
        "disabled",
        &(mode == Membership::Absent).into(),
    )?;
    menu.set_attribute("data-mode", mode.key())
}

fn member(menu: &Element) -> Result<Membership, JsValue> {
    Membership::parse(&attr(menu, "data-mode")?).ok_or(JsValue::NULL)
}

fn add_cell(grid: &Element, row: &Element, port: &str, mode: Membership) -> Result<(), JsValue> {
    let last = child(row, "td.cbi-section-actions")?;
    last.insert_adjacent_html("beforebegin", &template(grid, "cell")?)?;
    let cell = last.previous_element_sibling().ok_or(JsValue::NULL)?;
    cell.set_attribute("data-port", port)?;
    cell.set_attribute("data-title", port)?;
    let menu = child(&cell, ".cbi-dropdown")?;
    menu.set_attribute("aria-label", port)?;
    set(&menu, mode)
}

fn append(
    grid: &Element,
    sid: &str,
    vid: &str,
    local: bool,
    states: &[Membership],
) -> Result<(), JsValue> {
    let body = child(grid, "tbody")?;
    body.insert_adjacent_html("beforeend", &template(grid, "row")?)?;
    let row = body.last_element_child().ok_or(JsValue::NULL)?;
    let seq = grid
        .get_attribute("data-next")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or_default();
    grid.set_attribute("data-next", &(seq + 1).to_string())?;
    let key = if sid.is_empty() {
        format!("new-{seq}")
    } else {
        sid.to_owned()
    };
    let id = format!("check-vlan-{key}");
    row.set_attribute("data-sid", &key)?;
    row.set_attribute("data-original", sid)?;
    let check = child(&row, "input[type=checkbox]")?;
    check.set_attribute("id", &id)?;
    child(&row, "label")?.set_attribute("for", &id)?;
    dialog::set(&check, "checked", &local.into())?;
    dialog::set(&child(&row, "input[type=text]")?, "value", &vid.into())?;
    for (i, port) in ports(grid)?.iter().enumerate() {
        add_cell(
            grid,
            &row,
            &attr(port, "data-port")?,
            states.get(i).copied().unwrap_or(Membership::Absent),
        )?;
    }
    // Theme styles override [hidden] on table rows. An empty-state
    // row still occupies an extra line unless it is detached.
    if let Some(empty) = grid.query_selector("tbody .placeholder")? {
        empty.remove();
    }
    Ok(())
}

fn rows(grid: &Element) -> Result<Vec<Element>, JsValue> {
    items(grid, "tbody tr[data-sid]")
}

pub(super) fn initialize(panel: &Element) -> Result<(), JsValue> {
    let grid = child(panel, "[data-vlans]")?;
    let data = Value(JSON::parse(&attr(&grid, "data-vlans")?)?);
    grid.set_attribute(
        "data-empty",
        &child(&grid, "tbody .placeholder")?.outer_html(),
    )?;
    grid.set_attribute("data-members", &checked(panel)?.join("\t"))?;
    for port in data.get("ports").items() {
        head(&grid, &port.get("name").raw(), Some(&port))?;
    }
    for row in data.get("rows").items() {
        let states = row
            .get("states")
            .items()
            .filter_map(|v| Membership::parse(&v.raw()))
            .collect::<Vec<_>>();
        append(
            &grid,
            &row.get("sid").raw(),
            &row.get("vid").raw(),
            row.get("local").truthy(),
            &states,
        )?;
    }
    Ok(())
}

fn columns(panel: &Element, grid: &Element) -> Result<(), JsValue> {
    let mut members = checked(panel)?;
    let key = members.join("\t");
    if attr(grid, "data-members")? == key {
        return Ok(());
    }
    let data = Value(JSON::parse(&attr(grid, "data-vlans")?)?);
    grid.set_attribute("data-members", &key)?;
    for el in items(grid, "thead th[data-port]")? {
        el.remove();
    }
    members.sort();
    for port in &members {
        let old = data
            .get("ports")
            .items()
            .find(|v| v.get("name").raw() == *port);
        head(grid, port, old.as_ref())?;
    }
    for row in rows(grid)? {
        let mut old = std::collections::BTreeMap::new();
        for cell in items(&row, "td[data-port]")? {
            old.insert(
                attr(&cell, "data-port")?,
                member(&child(&cell, ".cbi-dropdown")?)?,
            );
            cell.remove();
        }
        for port in &members {
            add_cell(
                grid,
                &row,
                port,
                old.get(port).copied().unwrap_or(Membership::Absent),
            )?;
        }
    }
    Ok(())
}

pub(super) fn collect(panel: &Element, first: &mut Option<String>) -> Result<JsValue, JsValue> {
    let grid = child(panel, "[data-vlans]")?;
    columns(panel, &grid)?;
    let values = Array::new();
    let mut ids = std::collections::BTreeSet::new();
    if let Some(removed) = grid.get_attribute("data-removed") {
        for id in removed.split_whitespace() {
            values.push(&Array::of1(&id.into()));
        }
    }
    for row in rows(&grid)? {
        let input = child(&row, "input[type=text]")?;
        let vid = value(&input)?;
        let invalid = problem("vlan", &vid).is_some();
        let unique = ids.insert(vid.parse::<u16>().unwrap_or_default());
        input
            .class_list()
            .toggle_with_force("cbi-input-invalid", invalid || !unique)?;
        if invalid || !unique {
            let issue = if invalid {
                "Expecting: value between 1 and 4094".into()
            } else {
                attr(&grid, "data-conflict")?
            };
            input.set_attribute("data-tooltip", &issue)?;
            input.set_attribute("data-tooltip-style", "error")?;
            first.get_or_insert(issue);
        } else {
            input.remove_attribute("data-tooltip")?;
            input.remove_attribute("data-tooltip-style")?;
        }
        let local = widgets::checked(&child(&row, "input[type=checkbox]")?)?;
        let cells = Array::new();
        for td in items(&row, "td[data-port]")? {
            let mode = member(&child(&td, ".cbi-dropdown")?)?;
            cells.push(&Array::of2(
                &attr(&td, "data-port")?.into(),
                &mode.key().into(),
            ));
        }
        let fields = Array::of3(
            &attr(&row, "data-original")?.into(),
            &vid.into(),
            &local.into(),
        );
        fields.push(&cells);
        values.push(&fields);
    }
    Ok(values.into())
}

fn primary(grid: &Element, menu: &Element) -> Result<(), JsValue> {
    let port = attr(
        &menu.closest("td[data-port]")?.ok_or(JsValue::NULL)?,
        "data-port",
    )?;
    for cell in items(grid, "td[data-port]")? {
        if attr(&cell, "data-port")? != port {
            continue;
        }
        let other = child(&cell, ".cbi-dropdown")?;
        if !other.is_same_node(Some(menu)) && member(&other)?.primary() {
            set(&other, member(&other)?.toggle("*"))?;
        }
    }
    Ok(())
}

pub(super) fn click(panel: &Element, el: &Element, op: &str) -> Result<bool, JsValue> {
    let Some(grid) = el.closest("[data-vlans]")? else {
        return Ok(false);
    };
    match op {
        "vlan-add" => {
            let name = value(&child(panel, "[data-name=name_complex] input")?)?;
            if problem("name_complex", &name).is_some() {
                return Ok(true);
            }
            let mut max = 0;
            for input in items(&grid, "tbody input[type=text]")? {
                let id = value(&input)?;
                if problem("vlan", &id).is_some() {
                    return Ok(true);
                }
                max = max.max(id.parse::<u16>().unwrap_or_default());
            }
            append(&grid, "", &(max + 1).to_string(), true, &[])?;
            child(&grid, "tbody tr:last-child input[type=text]")?
                .unchecked_ref::<HtmlElement>()
                .focus()?;
            for input in items(
                panel,
                "[data-name=type] select,[data-name=name_complex] input",
            )? {
                input.set_attribute("disabled", "")?;
            }
            let filter = child(panel, "[data-name=vlan_filtering] input")?;
            if !filter.has_attribute("data-edited") {
                dialog::set(&filter, "checked", &true.into())?;
            }
        }
        "vlan-remove" => {
            let row = el.closest("tr[data-original]")?.ok_or(JsValue::NULL)?;
            let sid = attr(&row, "data-original")?;
            if !sid.is_empty() {
                let removed = grid.get_attribute("data-removed").unwrap_or_default();
                grid.set_attribute("data-removed", &format!("{removed} {sid}"))?;
            }
            row.remove();
            if rows(&grid)?.is_empty() {
                child(&grid, "tbody")?
                    .insert_adjacent_html("beforeend", &attr(&grid, "data-empty")?)?;
            }
            child(&grid, "button[data-op=vlan-add]")?
                .unchecked_ref::<HtmlElement>()
                .focus()?;
        }
        _ => {
            let Some(menu) = el.closest(".cbi-dropdown")? else {
                return Ok(false);
            };
            if menu.has_attribute("open")
                && let Some(item) = el.closest("ul.dropdown > li[data-value]")?
            {
                if !item.has_attribute("unselectable") {
                    let next = member(&menu)?.toggle(&attr(&item, "data-value")?);
                    if next.primary() {
                        primary(&grid, &menu)?;
                    }
                    set(&menu, next)?;
                }
            } else if !menu.has_attribute("open") && !el.matches("input")? {
                super::changes::open_dropdown(&menu)?;
            } else {
                choices::click(&menu, el)?;
            }
            // Opening a menu is not a layout change. Measuring the
            // width of an already constrained action cell shrinks the
            // button by another padding width on each individual click.
            return Ok(true);
        }
    }
    measure(&grid)?;
    Ok(true)
}

pub(super) fn measure(panel: &Element) -> Result<(), JsValue> {
    if let Some(table) = panel.query_selector("#cbi-network-bridge-vlan table")? {
        for cell in items(&table, ".cbi-section-actions")? {
            cell.remove_attribute("style")?;
        }
        super::super::grid::measure(&table)?;
        child(&table, ".cbi-section-table-descr .cbi-section-actions")?
            .remove_attribute("style")?;
    }
    Ok(())
}
