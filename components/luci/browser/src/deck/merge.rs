//! Merge fresh markup into the page. Nodes which stay the same keep their
//! identity, so focus, scroll position, hover and canvases are not lost to a
//! refresh. `data-key` names a node among its siblings; `data-keep` leaves
//! everything inside a node to its owner.

use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlTemplateElement, Node};

pub fn into(doc: &Document, root: &Element, html: &str) -> Result<(), JsValue> {
    let template: HtmlTemplateElement = doc.create_element("template")?.dyn_into()?;
    template.set_inner_html(html);
    children(root, &template.content())
}

fn key(node: &Node) -> Option<String> {
    node.dyn_ref::<Element>()?.get_attribute("data-key")
}

fn same(old: &Node, new: &Node) -> bool {
    old.node_type() == new.node_type() && old.node_name() == new.node_name() && key(old) == key(new)
}

fn attributes(old: &Element, new: &Element) -> Result<(), JsValue> {
    let names = new.get_attribute_names();
    for name in names.iter().filter_map(|n| n.as_string()) {
        let value = new.get_attribute(&name).unwrap_or_default();
        if old.get_attribute(&name).as_deref() != Some(&value) {
            old.set_attribute(&name, &value)?;
        }
    }
    for name in old
        .get_attribute_names()
        .iter()
        .filter_map(|n| n.as_string())
    {
        if !new.has_attribute(&name) {
            old.remove_attribute(&name)?;
        }
    }
    Ok(())
}

fn children(old: &Node, new: &Node) -> Result<(), JsValue> {
    let mut place = old.first_child();
    let mut next = new.first_child();
    while let Some(fresh) = next {
        next = fresh.next_sibling();
        // A keyed node may have moved: look for it further on.
        let wanted = key(&fresh);
        let mut found = place.clone();
        if wanted.is_some() {
            while let Some(node) = &found
                && !same(node, &fresh)
            {
                found = node.next_sibling();
            }
        }
        match found.filter(|node| same(node, &fresh)) {
            Some(node) => {
                if place.as_ref() == Some(&node) {
                    place = node.next_sibling();
                } else {
                    old.insert_before(&node, place.as_ref())?;
                }
                update(&node, &fresh)?;
            }
            None => {
                old.insert_before(&fresh, place.as_ref())?;
            }
        }
    }
    while let Some(node) = place {
        place = node.next_sibling();
        old.remove_child(&node)?;
    }
    Ok(())
}

fn update(old: &Node, new: &Node) -> Result<(), JsValue> {
    let (Some(a), Some(b)) = (old.dyn_ref::<Element>(), new.dyn_ref::<Element>()) else {
        if old.node_value() != new.node_value() {
            old.set_node_value(new.node_value().as_deref());
        }
        return Ok(());
    };
    if a.has_attribute("data-keep") {
        return Ok(());
    }
    attributes(a, b)?;
    children(old, new)
}
