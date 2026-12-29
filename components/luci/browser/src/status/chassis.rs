//! The view owns pointer capture across overview replacements. No render loop.
use crate::listen;
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, KeyboardEvent, PointerEvent};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    yaw: f64,
    pitch: f64,
}
const HOME: Pose = Pose {
    yaw: -28.,
    pitch: 16.,
};
impl Pose {
    fn rotate(self, dx: f64, dy: f64) -> Self {
        Self {
            yaw: (self.yaw + dx) % 360.,
            pitch: (self.pitch + dy).clamp(0., 90.),
        }
    }
    fn key(self, key: &str) -> Option<Self> {
        Some(match key {
            "ArrowLeft" => self.rotate(-15., 0.),
            "ArrowRight" => self.rotate(15., 0.),
            "ArrowUp" => self.rotate(0., 10.),
            "ArrowDown" => self.rotate(0., -10.),
            "Home" => HOME,
            _ => return None,
        })
    }
}
fn stage(view: &Element) -> Option<HtmlElement> {
    view.query_selector("[data-ax]").ok()??.dyn_into().ok()
}
fn paint(view: &Element, pose: Pose) -> Result<(), JsValue> {
    let Some(node) = stage(view) else {
        return Ok(());
    };
    node.style()
        .set_property("--yaw", &format!("{}deg", pose.yaw))?;
    node.style()
        .set_property("--pitch", &format!("{}deg", -pose.pitch))?;
    let selected = match (pose.yaw.rem_euclid(360.), pose.pitch) {
        (_, 90.) => "top",
        (0., 0.) => "0",
        (180., 0.) => "180",
        (90. | 270., 0.) => "90",
        _ => "",
    };
    let controls = node.query_selector_all("[data-pose]")?;
    for i in 0..controls.length() {
        if let Some(el) = controls
            .item(i)
            .and_then(|item| item.dyn_into::<Element>().ok())
        {
            let pressed = if el.get_attribute("data-pose").as_deref() == Some(selected) {
                "true"
            } else {
                "false"
            };
            if el.get_attribute("aria-pressed").as_deref() != Some(pressed) {
                el.set_attribute("aria-pressed", pressed)?;
            }
        }
    }
    Ok(())
}
fn enable(node: &HtmlElement) -> Result<(), JsValue> {
    // Keep the static fallback if the separate stylesheet did not load.
    if web_sys::window()
        .and_then(|w| w.get_computed_style(node).ok().flatten())
        .and_then(|s| s.get_property_value("--ax-ready").ok())
        .is_none_or(|v| v.trim() != "1")
    {
        return Ok(());
    }
    node.set_tab_index(0);
    node.set_attribute("data-ready", "")?;
    Ok(())
}
pub(super) fn refresh(view: &Element, incoming: &Element) -> Result<(), JsValue> {
    let Some(next) = stage(incoming) else {
        return Ok(());
    };
    if let Some(prev) = stage(view) {
        if let Some(selected) = prev
            .query_selector("button[aria-pressed=true]")?
            .and_then(|b| b.get_attribute("data-pose"))
            && let Some(btn) = next.query_selector(&format!(r#"[data-pose="{selected}"]"#))?
        {
            btn.set_attribute("aria-pressed", "true")?;
        }
        for key in ["--yaw", "--pitch"] {
            next.style()
                .set_property(key, &prev.style().get_property_value(key)?)?;
        }
    }
    Ok(())
}
pub(super) fn activate(view: &Element) -> Result<(), JsValue> {
    let pose = Rc::new(Cell::new(HOME));
    let drag = Rc::new(Cell::new(None));
    for kind in [
        "pointerdown",
        "pointermove",
        "pointerup",
        "pointercancel",
        "lostpointercapture",
    ] {
        let root = view.clone();
        let drag = drag.clone();
        let pose = pose.clone();
        listen(view, kind, move |e| {
            let Ok(p) = e.dyn_into::<PointerEvent>() else {
                return;
            };
            let id = p.pointer_id();
            if kind == "pointerdown" {
                if !p.is_primary() || p.button() != 0 || drag.get().is_some() {
                    return;
                }
                let Some(el) = p.target().and_then(|v| v.dyn_into::<Element>().ok()) else {
                    return;
                };
                if !matches!(el.closest("[data-ready],button"),Ok(Some(ref n)) if n.has_attribute("data-ax"))
                {
                    return;
                }
                let Some(node) = stage(&root) else { return };
                if root.set_pointer_capture(id).is_ok() {
                    drag.set(Some((
                        id,
                        p.client_x(),
                        p.client_y(),
                        pose.get(),
                        node.client_width().max(1),
                        node.client_height().max(1),
                    )));
                    let _ = root.set_attribute("data-orbit", "");
                }
                return;
            }
            let Some((active, x, y, start, w, h)) = drag.get() else {
                return;
            };
            if id != active {
                return;
            }
            if kind != "pointermove" {
                drag.set(None);
                let _ = root.remove_attribute("data-orbit");
                return;
            }
            let dx = f64::from(p.client_x() - x);
            let dy = f64::from(p.client_y() - y);
            if dx.abs().max(dy.abs()) < 3. || (p.pointer_type() == "touch" && dy.abs() >= dx.abs())
            {
                return;
            }
            pose.set(start.rotate(dx * 180. / f64::from(w), dy * 90. / f64::from(h)));
            let _ = paint(&root, pose.get());
        })?;
    }
    for kind in ["click", "keydown"] {
        let root = view.clone();
        let pose = pose.clone();
        listen(view, kind, move |e| {
            let Some(el) = e.target().and_then(|v| v.dyn_into::<Element>().ok()) else {
                return;
            };
            if !matches!(el.closest("[data-ax][data-ready]"), Ok(Some(_))) {
                return;
            }
            let next = if let Some(key) = e.dyn_ref::<KeyboardEvent>() {
                if key.alt_key() || key.ctrl_key() || key.meta_key() {
                    return;
                }
                let Some(next) = pose.get().key(&key.key()) else {
                    return;
                };
                e.prevent_default();
                next
            } else {
                match el.get_attribute("data-pose").as_deref() {
                    Some("top") => Pose {
                        yaw: 0.,
                        pitch: 90.,
                    },
                    Some("0") => Pose { yaw: 0., pitch: 0. },
                    Some("180") => Pose {
                        yaw: 180.,
                        pitch: 0.,
                    },
                    Some("90") => Pose {
                        yaw: 90.,
                        pitch: 0.,
                    },
                    _ => return,
                }
            };
            pose.set(next);
            let _ = paint(&root, next);
        })?;
    }
    if let Some(node) = stage(view) {
        enable(&node)?;
    }
    Ok(())
}

pub(super) fn restore(view: &Element, focus: Option<String>) {
    let Some(node) = stage(view) else { return };
    if enable(&node).is_err() {
        return;
    }
    if let Some(key) = focus {
        // A focused control may be far above the viewport after scrolling.
        let options = web_sys::FocusOptions::new();
        options.set_prevent_scroll(true);
        if key.is_empty() {
            let _ = node.focus_with_options(&options);
        } else if let Ok(Some(el)) = node.query_selector(&format!(r#"[data-pose="{key}"]"#))
            && let Ok(el) = el.dyn_into::<HtmlElement>()
        {
            let _ = el.focus_with_options(&options);
        }
    }
}
#[test]
fn orbit_is_bounded_and_keyboard_reset_is_exact() {
    assert_eq!(HOME.rotate(720., 100.).pitch, 90.);
    assert_eq!(HOME.rotate(-720., -100.).pitch, 0.);
    assert_eq!(HOME.key("ArrowRight").unwrap().key("Home"), Some(HOME));
    assert_eq!(HOME.key("Tab"), None);
}
