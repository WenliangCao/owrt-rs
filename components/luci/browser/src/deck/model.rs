//! The same AX3000T canvas moves between the overview and hardware views.
//! A pose, size, light or port change schedules a frame. Idle views have no loop.

use super::{gl, state::text};
use crate::{json::Json, listen};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use web_sys::{
    CanvasRenderingContext2d, Document, Element, HtmlCanvasElement, KeyboardEvent, PointerEvent,
    WebGl2RenderingContext as Gl, WebGlUniformLocation, Window,
};

const VERTEX: &str = "#version 300 es
void main(){vec2 v=vec2((gl_VertexID<<1)&2,gl_VertexID&2);gl_Position=vec4(v*2.-1.,0,1);}";
const FRAGMENT: &str = include_str!("model.frag");
/// OpenWrt DSA order, viewed from behind.
pub const JACKS: [&str; 4] = ["wan", "lan2", "lan3", "lan4"];

pub fn supported(base: &Json) -> bool {
    match text(base, "board") {
        "xiaomi,mi-router-ax3000t" | "xiaomi,mi-router-ax3000t-ubootmod" => true,
        "" => matches!(
            text(base, "model"),
            "Xiaomi Mi Router AX3000T" | "Xiaomi Router AX3000T"
        ),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    yaw: f64,
    pitch: f64,
}

const HOME: Pose = Pose {
    yaw: -156.,
    pitch: 14.,
};
const REAR: Pose = Pose { yaw: 0., pitch: 8. };

impl Pose {
    fn turned(self, yaw: f64, pitch: f64) -> Self {
        Self {
            yaw: (self.yaw + yaw) % 360.,
            pitch: (self.pitch + pitch).clamp(-90., 90.),
        }
    }
    fn flip(self) -> Self {
        if self.yaw.to_radians().cos() >= 0. {
            HOME
        } else {
            REAR
        }
    }
    fn key(self, key: &str) -> Option<Self> {
        Some(match key {
            "ArrowLeft" => self.turned(-15., 0.),
            "ArrowRight" => self.turned(15., 0.),
            "ArrowUp" => self.turned(0., 10.),
            "ArrowDown" => self.turned(0., -10.),
            "Enter" => self.flip(),
            "Home" => HOME,
            _ => return None,
        })
    }

    /// Same camera and image plane as model.frag. The case and its hit targets
    /// must share the perspective divide even when seen from an angle.
    fn project(self, x: f64, y: f64, z: f64) -> (f64, f64) {
        let (sy, cy) = self.yaw.to_radians().sin_cos();
        let (sp, cp) = self.pitch.to_radians().sin_cos();
        let depth = x * sy + (z + 5.4) * cy;
        let scale = 120. / (120. - depth * cp - (y - 10.) * sp);
        (
            (x * cy - (z + 5.4) * sy) * scale,
            ((y - 10.) * cp - depth * sp) * scale,
        )
    }

    fn jack(self, u: f64, v: f64) -> Option<&'static str> {
        // Reject a grazing or occluded panel. All four sockets lie in a
        // 54 mm recess with 13.4 mm centre spacing.
        if self.yaw.to_radians().cos() < 0.55 || self.pitch.abs() > 50. {
            return None;
        }
        JACKS
            .into_iter()
            .enumerate()
            .map(|(n, port)| {
                let (x, y) = self.project((n as f64 - 1.5) * 1.34, 1.57, 1.08);
                (port, (u - x).hypot(v - y))
            })
            .filter(|(_, d)| *d < 0.97)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(port, _)| port)
    }

    /// Project the ends of the blades and both edges of the shell onto the
    /// shader's image plane. A top view must centre the lid, not empty air.
    fn frame(self, aspect: f64) -> [f32; 3] {
        let (mut left, mut right, mut low, mut high) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for (width, bottom, top, z) in [
            (11.25, 1.2, 2.35, -13.),
            (10.1, 0., 1., -9.4),
            (11.25, 0., 3.9, 1.08),
            (10.66, 2.7, 20.88, 2.22),
            (10.66, 4.7, 20.88, 1.02),
        ] {
            for x in [-width, width] {
                for y in [bottom, top] {
                    let (u, v) = self.project(x, y, z);
                    left = left.min(u);
                    right = right.max(u);
                    low = low.min(v);
                    high = high.max(v);
                }
            }
        }
        let height = (high - low).max((right - left) / aspect).max(21.);
        [
            ((left + right) * 0.5) as f32,
            ((low + high) * 0.5) as f32,
            (height * 1.09) as f32,
        ]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lamp {
    #[default]
    Unknown,
    Off,
    Blue,
    Yellow,
}

impl Lamp {
    pub fn read(base: &Json) -> Self {
        match text(base, "indicator") {
            "blue" => Self::Blue,
            "yellow" => Self::Yellow,
            "off" => Self::Off,
            _ => Self::Unknown,
        }
    }

    /// Small representation for topology and browsers without WebGL2.
    pub fn icon(self) -> String {
        let lens = match self {
            Self::Blue => "#24baff",
            Self::Yellow => "#ff9e35",
            _ => "#616f80",
        };
        format!(
            r##"<svg class="dk-art dk-ax-icon" role="img" aria-label="AX3000T" viewBox="0 0 224 208">
        <defs><linearGradient id="ax-white"><stop stop-color="#c0c8d1"/><stop offset=".2" stop-color="#f7f8fa"/><stop offset=".88" stop-color="#e5e8ed"/><stop offset="1" stop-color="#aab2bd"/></linearGradient><pattern id="ax-grid" width="4" height="3" patternUnits="userSpaceOnUse"><circle cx="2" cy="1.5" r=".7" fill="#8591a3"/></pattern></defs>
        <g fill="url(#ax-white)" stroke="#bbc2cb" stroke-width=".7"><rect x="19" y="8" width="17" height="132" rx="1.8"/><rect x="75" y="8" width="17" height="132" rx="1.8"/><rect x="132" y="8" width="17" height="132" rx="1.8"/><rect x="188" y="8" width="17" height="132" rx="1.8"/></g>
        <path fill="#98a2ae" d="M11 175H213L202 195H22Z"/><path fill="#f2f4f7" stroke="#ced4dd" d="M16 135H208L221 179H3Z"/><path fill="url(#ax-grid)" d="M17 139H207L216 176H8Z"/><path fill="#d9dee5" d="M3 179H221V189H3Z"/><rect x="103" y="182.4" width="18" height="3" rx="1.5" fill="{lens}"/></svg>"##
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub links: [bool; 4],
    pub picked: Option<usize>,
    pub dark: bool,
    pub lamp: Lamp,
}

struct Uniforms {
    size: Option<WebGlUniformLocation>,
    angle: Option<WebGlUniformLocation>,
    frame: Option<WebGlUniformLocation>,
    links: Option<WebGlUniformLocation>,
    quality: Option<WebGlUniformLocation>,
    dark: Option<WebGlUniformLocation>,
    lamp: Option<WebGlUniformLocation>,
    picked: Option<WebGlUniformLocation>,
}

#[derive(Clone, Copy)]
struct Drag {
    pointer: i32,
    start: (i32, i32),
    pose: Pose,
    moved: bool,
}

struct Inner {
    window: Window,
    canvas: HtmlCanvasElement,
    gl: Gl,
    uniforms: Uniforms,
    pose: Cell<Pose>,
    look: Cell<Look>,
    drag: Cell<Option<Drag>>,
    queued: Cell<bool>,
    frame: RefCell<Option<js_sys::Function>>,
}

pub struct Model(Rc<Inner>);

/// Alpha mask of the moulded legends. The upper strip holds the lid mark.
fn print(doc: &Document, gl: &Gl) -> Result<(), JsValue> {
    let sheet: HtmlCanvasElement = doc.create_element("canvas")?.dyn_into()?;
    sheet.set_width(1024);
    sheet.set_height(256);
    let pen: CanvasRenderingContext2d =
        sheet.get_context("2d")?.ok_or(JsValue::NULL)?.dyn_into()?;
    pen.set_text_align("center");
    pen.set_text_baseline("middle");
    pen.set_font("500 15px Helvetica,Arial,sans-serif");
    for (text, x) in [
        ("RESET", -6.56),
        ("⎓", -4.12),
        ("WAN/LAN", 0.),
        ("MESH", 4.12),
    ] {
        pen.fill_text(text, (x + 8.) * 64., 220.)?;
    }
    for x in [342., 562.] {
        pen.fill_rect(x, 219., 120., 1.5);
    }
    pen.set_font("500 22px Helvetica,Arial,sans-serif");
    pen.fill_text("NFC", 64., 64.)?;
    pen.set_font("500 39px Helvetica,Arial,sans-serif");
    pen.fill_text("xiaomi", 512., 64.)?;
    gl.bind_texture(
        Gl::TEXTURE_2D,
        Some(&gl.create_texture().ok_or(JsValue::NULL)?),
    );
    gl.pixel_storei(Gl::UNPACK_FLIP_Y_WEBGL, 1);
    gl.tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_html_canvas_element(
        Gl::TEXTURE_2D,
        0,
        Gl::RGBA as i32,
        1024,
        256,
        0,
        Gl::RGBA,
        Gl::UNSIGNED_BYTE,
        &sheet,
    )?;
    gl.generate_mipmap(Gl::TEXTURE_2D);
    Ok(())
}

impl Model {
    pub fn new(window: &Window, doc: &Document, label: &str) -> Option<Self> {
        let view: HtmlCanvasElement = doc.create_element("canvas").ok()?.dyn_into().ok()?;
        view.set_class_name("dk-canvas");
        view.set_tab_index(0);
        view.set_attribute("role", "img").ok()?;
        view.set_attribute("aria-label", label).ok()?;
        let gl = gl::context(&view)?;
        let program = gl::program(&gl, VERTEX, FRAGMENT)
            .map_err(|error| web_sys::console::warn_1(&error))
            .ok()?;
        gl.use_program(Some(&program));
        print(doc, &gl).ok()?;
        let at = |name| gl.get_uniform_location(&program, name);
        let uniforms = Uniforms {
            size: at("res"),
            angle: at("rot"),
            frame: at("frame"),
            links: at("link"),
            quality: at("quality"),
            dark: at("dark"),
            lamp: at("lamp"),
            picked: at("pick"),
        };
        let model = Self(Rc::new(Inner {
            window: window.clone(),
            canvas: view,
            gl,
            uniforms,
            pose: Cell::new(HOME),
            look: Cell::default(),
            drag: Cell::default(),
            queued: Cell::default(),
            frame: RefCell::default(),
        }));
        model.install().ok()?;
        Some(model)
    }

    fn install(&self) -> Result<(), JsValue> {
        let weak = Rc::downgrade(&self.0);
        let frame = Closure::<dyn FnMut(f64)>::new(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.queued.set(false);
                inner.draw();
            }
        });
        *self.0.frame.borrow_mut() = Some(frame.into_js_value().unchecked_into());
        let canvas = &self.0.canvas;
        for name in [
            "pointerdown",
            "pointermove",
            "pointerup",
            "pointercancel",
            "lostpointercapture",
        ] {
            let inner = self.0.clone();
            listen(canvas, name, move |event| {
                if let Some(event) = event.dyn_ref::<PointerEvent>() {
                    inner.pointer(name, event);
                }
            })?;
        }
        let inner = self.0.clone();
        listen(canvas, "dblclick", move |_| inner.turn(HOME))?;
        let inner = self.0.clone();
        listen(canvas, "keydown", move |event| {
            if let Some(key) = event.dyn_ref::<KeyboardEvent>()
                && !key.alt_key()
                && !key.ctrl_key()
                && !key.meta_key()
                && let Some(pose) = inner.pose.get().key(&key.key())
            {
                event.prevent_default();
                inner.turn(pose);
            }
        })?;
        let inner = self.0.clone();
        listen(&self.0.window, "resize", move |_| inner.queue())
    }

    pub fn angle(&self, name: &str) {
        self.0.turn(match name {
            "rear" => REAR,
            "side" => Pose {
                yaw: -90.,
                pitch: 2.,
            },
            "top" => Pose {
                yaw: 180.,
                pitch: 90.,
            },
            "front" => Pose {
                yaw: 180.,
                pitch: 5.,
            },
            _ => HOME,
        });
    }

    pub fn show(&self, host: &Element, look: Look) {
        let inner = &self.0;
        let mounted = inner.canvas.parent_element().as_ref() == Some(host);
        if !mounted {
            inner.drag.set(None);
            host.set_text_content(None);
            let _ = host.append_child(&inner.canvas);
        }
        if inner.look.replace(look) != look || !mounted {
            inner.queue();
        }
    }
}

impl Inner {
    fn turn(&self, pose: Pose) {
        self.pose.set(pose);
        self.queue();
    }

    fn pointer(&self, name: &str, event: &PointerEvent) {
        let pointer = event.pointer_id();
        let pos = (event.client_x(), event.client_y());
        if name == "pointerdown" {
            if event.is_primary()
                && event.button() == 0
                && self.canvas.set_pointer_capture(pointer).is_ok()
            {
                self.drag.set(Some(Drag {
                    pointer,
                    start: pos,
                    pose: self.pose.get(),
                    moved: false,
                }));
            }
            return;
        }
        let Some(mut drag) = self.drag.get().filter(|d| d.pointer == pointer) else {
            return;
        };
        if name != "pointermove" {
            self.drag.set(None);
            if name == "pointerup" && !drag.moved {
                if let Some(button) = self.port_button(pos) {
                    button.click();
                } else {
                    self.turn(drag.pose.flip());
                }
            } else {
                self.queue();
            }
            return;
        }
        let dx = f64::from(pos.0 - drag.start.0);
        let dy = f64::from(pos.1 - drag.start.1);
        if !drag.moved && dx.hypot(dy) < 4. {
            return;
        }
        drag.moved = true;
        self.drag.set(Some(drag));
        let width = f64::from(self.canvas.client_width().max(1));
        let height = f64::from(self.canvas.client_height().max(1));
        self.turn(drag.pose.turned(-dx * 270. / width, dy * 100. / height));
    }

    /// The corresponding row already owns selection, orientation and redraw.
    fn port_button(&self, (x, y): (i32, i32)) -> Option<web_sys::HtmlElement> {
        self.look.get().picked?;
        let rect = self.canvas.get_bounding_client_rect();
        let pose = self.pose.get();
        let [cx, cy, h] = pose.frame(rect.width() / rect.height());
        let pixel = f64::from(h) / rect.height();
        let u = f64::from(cx) + (f64::from(x) - rect.left() - rect.width() / 2.) * pixel;
        let v = f64::from(cy) + (rect.top() + rect.height() / 2. - f64::from(y)) * pixel;
        let name = pose.jack(u, v)?;
        self.canvas
            .closest(".dk-device")
            .ok()??
            .query_selector(&format!(r#"[data-act="port:{name}"]"#))
            .ok()??
            .dyn_into()
            .ok()
    }

    fn queue(&self) {
        if !self.queued.replace(true)
            && let Some(frame) = &*self.frame.borrow()
        {
            let _ = self.window.request_animation_frame(frame);
        }
    }

    fn draw(&self) {
        let (w, h) = (self.canvas.client_width(), self.canvas.client_height());
        if w <= 0 || h <= 0 {
            return;
        }
        let ratio = self.window.device_pixel_ratio().clamp(1., 2.);
        let size = ((f64::from(w) * ratio) as u32, (f64::from(h) * ratio) as u32);
        if (self.canvas.width(), self.canvas.height()) != size {
            self.canvas.set_width(size.0);
            self.canvas.set_height(size.1);
        }
        let (gl, at) = (&self.gl, &self.uniforms);
        let (pose, look) = (self.pose.get(), self.look.get());
        gl.viewport(0, 0, size.0 as i32, size.1 as i32);
        gl.uniform2f(at.size.as_ref(), size.0 as f32, size.1 as f32);
        gl.uniform2f(
            at.angle.as_ref(),
            pose.yaw.to_radians() as f32,
            pose.pitch.to_radians() as f32,
        );
        let [x, y, height] = pose.frame(f64::from(w) / f64::from(h));
        gl.uniform3f(at.frame.as_ref(), x, y, height);
        let on = look.links.map(|on| f32::from(u8::from(on)));
        gl.uniform4f(at.links.as_ref(), on[0], on[1], on[2], on[3]);
        gl.uniform1f(
            at.quality.as_ref(),
            if self.drag.get().is_some() { 0. } else { 1. },
        );
        gl.uniform1f(at.dark.as_ref(), if look.dark { 1. } else { 0. });
        let lamp = match look.lamp {
            Lamp::Blue => 1.,
            Lamp::Yellow => 2.,
            Lamp::Unknown | Lamp::Off => 0.,
        };
        gl.uniform1f(at.lamp.as_ref(), lamp);
        gl.uniform1f(at.picked.as_ref(), look.picked.map_or(-9., |n| n as f32));
        gl.draw_arrays(Gl::TRIANGLES, 0, 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_uniform_is_declared_by_the_shader() {
        for name in [
            "res", "rot", "frame", "link", "quality", "dark", "lamp", "pick", "print",
        ] {
            assert!(
                FRAGMENT
                    .lines()
                    .any(|line| line.starts_with("uniform") && line.contains(&format!(" {name};"))),
                "{name}"
            );
        }
        assert!(FRAGMENT.starts_with("#version 300 es\n"));
    }

    #[test]
    fn turning_is_bounded_and_home_resets() {
        let pose = HOME.turned(0., 500.);
        assert_eq!(pose.pitch, 90.);
        assert_eq!(pose.turned(0., -500.).pitch, -90.);
        assert_eq!(pose.key("Home"), Some(HOME));
        assert_eq!(HOME.key("Enter"), Some(REAR));
        assert_eq!(REAR.key("Enter"), Some(HOME));
        assert_eq!(pose.key("Tab"), None);
    }

    #[test]
    fn only_the_visible_rear_panel_has_clickable_jacks() {
        for pose in [REAR, REAR.turned(-40., 25.), REAR.turned(48., 12.)] {
            for (x, port) in [
                (-2.01, "wan"),
                (-0.67, "lan2"),
                (0.67, "lan3"),
                (2.01, "lan4"),
            ] {
                let (u, v) = pose.project(x, 1.57, 1.08);
                assert_eq!(pose.jack(u, v), Some(port));
                assert_eq!(HOME.jack(u, v), None);
            }
            let (dc_x, dc_y) = pose.project(-4.12, 1.57, 1.08);
            assert_eq!(pose.jack(dc_x, dc_y), None);
        }
    }

    #[test]
    fn exact_board_id_wins_over_a_model_label() {
        let data = |s: &str| crate::json::parse(s).unwrap();
        assert!(supported(&data(
            r#"{"board":"xiaomi,mi-router-ax3000t-ubootmod"}"#
        )));
        assert!(supported(&data(r#"{"model":"Xiaomi Router AX3000T"}"#)));
        assert!(!supported(&data(
            r#"{"board":"other","model":"Xiaomi Router AX3000T"}"#
        )));
        assert_eq!(Lamp::read(&data("{}")), Lamp::Unknown);
    }
}
