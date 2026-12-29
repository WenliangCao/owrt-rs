//! The drawn router. It renders when something changed, and keeps rendering
//! only while a pointer is on it: a still picture costs no processor time.

use super::gl;
use crate::listen;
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
/// Rear jacks from left to right, as printed on the case.
pub const JACKS: [&str; 4] = ["wan", "lan2", "lan3", "lan4"];
pub const BOARD: &str = "xiaomi,mi-router-ax3000t";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    yaw: f64,
    pitch: f64,
}

const HOME: Pose = Pose {
    yaw: -24.,
    pitch: 19.,
};

impl Pose {
    fn turned(self, yaw: f64, pitch: f64) -> Self {
        Self {
            yaw: (self.yaw + yaw) % 360.,
            // Never from below: there is nothing to see under the desk.
            pitch: (self.pitch + pitch).clamp(-4., 80.),
        }
    }
    fn key(self, key: &str) -> Option<Self> {
        Some(match key {
            "ArrowLeft" => self.turned(-15., 0.),
            "ArrowRight" => self.turned(15., 0.),
            "ArrowUp" => self.turned(0., 10.),
            "ArrowDown" => self.turned(0., -10.),
            "Home" => HOME,
            _ => return None,
        })
    }
}

/// What the picture shows besides its angle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub links: [bool; 4],
    pub picked: Option<usize>,
    pub dark: bool,
}

struct Uniforms {
    size: Option<WebGlUniformLocation>,
    angle: Option<WebGlUniformLocation>,
    links: Option<WebGlUniformLocation>,
    quality: Option<WebGlUniformLocation>,
    dark: Option<WebGlUniformLocation>,
    distance: Option<WebGlUniformLocation>,
    flow: Option<WebGlUniformLocation>,
    picked: Option<WebGlUniformLocation>,
}

struct Inner {
    window: Window,
    canvas: HtmlCanvasElement,
    print: HtmlCanvasElement,
    gl: Gl,
    uniforms: Uniforms,
    pose: Cell<Pose>,
    look: Cell<Look>,
    drag: Cell<Option<(f64, f64)>>,
    hover: Cell<bool>,
    queued: Cell<bool>,
    size: Cell<(u32, u32)>,
    frame: RefCell<Option<js_sys::Function>>,
}

#[derive(Clone)]
pub struct Model(Rc<Inner>);

/// The legends of the rear panel; linked ports are printed in colour.
fn print(canvas: &HtmlCanvasElement, look: Look) -> Result<(), JsValue> {
    let pen: CanvasRenderingContext2d =
        canvas.get_context("2d")?.ok_or(JsValue::NULL)?.dyn_into()?;
    let (w, h) = (f64::from(canvas.width()), f64::from(canvas.height()));
    pen.clear_rect(0., 0., w, h);
    pen.set_text_align("center");
    pen.set_text_baseline("middle");
    let write = |text: &str, x: f64, color: &str, bold: bool| {
        pen.set_font(&format!(
            "{} 46px -apple-system,Helvetica,Arial,sans-serif",
            if bold { 700 } else { 600 }
        ));
        pen.set_fill_style_str(color);
        pen.fill_text(text, (x + 8.) / 16. * w, h - 0.52 / 3.9 * h)
    };
    for (n, name) in JACKS.iter().enumerate() {
        let on = look.links[n] || look.picked == Some(n);
        let color = if on { "#1262e0" } else { "#6b727c" };
        write(&name.to_uppercase(), -2.065 + n as f64 * 1.33, color, on)?;
    }
    for (text, x) in [("RESET", -6.5), ("DC 12V", -4.1), ("MESH", 4.)] {
        write(text, x, "#6b727c", false)?;
    }
    Ok(())
}

impl Model {
    pub fn new(window: &Window, doc: &Document, label: &str) -> Option<Self> {
        let canvas = |id: &str| {
            let node = doc.create_element("canvas").ok()?;
            node.set_attribute("class", id).ok()?;
            node.dyn_into::<HtmlCanvasElement>().ok()
        };
        let (view, sheet) = (canvas("dk-canvas")?, canvas("")?);
        view.set_attribute("tabindex", "0").ok()?;
        view.set_attribute("role", "img").ok()?;
        view.set_attribute("aria-label", label).ok()?;
        sheet.set_width(2048);
        sheet.set_height(500);
        let gl = gl::context(&view)?;
        let program = gl::program(&gl, VERTEX, FRAGMENT)
            .map_err(|error| web_sys::console::warn_1(&error))
            .ok()?;
        gl.use_program(Some(&program));
        gl.bind_texture(Gl::TEXTURE_2D, gl.create_texture().as_ref());
        for (name, value) in [
            (Gl::TEXTURE_MIN_FILTER, Gl::LINEAR_MIPMAP_LINEAR),
            (Gl::TEXTURE_WRAP_S, Gl::CLAMP_TO_EDGE),
            (Gl::TEXTURE_WRAP_T, Gl::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameteri(Gl::TEXTURE_2D, name, value as i32);
        }
        gl.pixel_storei(Gl::UNPACK_FLIP_Y_WEBGL, 1);
        let at = |name| gl.get_uniform_location(&program, name);
        let uniforms = Uniforms {
            size: at("res"),
            angle: at("rot"),
            links: at("link"),
            quality: at("quality"),
            dark: at("dark"),
            distance: at("dist0"),
            flow: at("flow"),
            picked: at("pick"),
        };
        let model = Self(Rc::new(Inner {
            window: window.clone(),
            canvas: view,
            print: sheet,
            gl,
            uniforms,
            pose: Cell::new(HOME),
            look: Cell::default(),
            drag: Cell::default(),
            hover: Cell::default(),
            queued: Cell::default(),
            size: Cell::default(),
            frame: RefCell::default(),
        }));
        model.install().ok()?;
        Some(model)
    }

    fn install(&self) -> Result<(), JsValue> {
        let weak = Rc::downgrade(&self.0);
        let frame = Closure::<dyn FnMut(f64)>::new(move |now: f64| {
            let Some(inner) = weak.upgrade() else { return };
            inner.queued.set(false);
            inner.draw(now);
            if inner.hover.get() || inner.drag.get().is_some() {
                inner.queue();
            }
        });
        *self.0.frame.borrow_mut() = Some(frame.into_js_value().unchecked_into());
        let canvas = &self.0.canvas;
        let on = |name: &str, act: fn(&Inner, &PointerEvent)| {
            let inner = self.0.clone();
            listen(canvas, name, move |event| {
                if let Some(event) = event.dyn_ref::<PointerEvent>() {
                    act(&inner, event);
                    inner.queue();
                }
            })
        };
        on("pointerdown", |inner, event| {
            if event.button() == 0 {
                inner
                    .drag
                    .set(Some((event.client_x().into(), event.client_y().into())));
                let _ = inner.canvas.set_pointer_capture(event.pointer_id());
            }
        })?;
        on("pointermove", |inner, event| {
            let at = (f64::from(event.client_x()), f64::from(event.client_y()));
            if let Some((x, y)) = inner.drag.get() {
                inner.drag.set(Some(at));
                inner
                    .pose
                    .set(inner.pose.get().turned((x - at.0) * 0.5, (at.1 - y) * 0.4));
            }
        })?;
        for name in ["pointerup", "pointercancel"] {
            on(name, |inner, _| inner.drag.set(None))?;
        }
        on("pointerenter", |inner, event| {
            inner.hover.set(event.pointer_type() == "mouse")
        })?;
        on("pointerleave", |inner, _| inner.hover.set(false))?;
        let inner = self.0.clone();
        listen(canvas, "dblclick", move |_| {
            inner.pose.set(HOME);
            inner.queue();
        })?;
        let inner = self.0.clone();
        listen(canvas, "keydown", move |event| {
            if let Some(key) = event.dyn_ref::<KeyboardEvent>()
                && let Some(pose) = inner.pose.get().key(&key.key())
            {
                event.prevent_default();
                inner.pose.set(pose);
                inner.queue();
            }
        })?;
        let inner = self.0.clone();
        listen(&self.0.window, "resize", move |_| inner.queue())
    }

    /// Put the canvas into the open view and bring the picture up to date.
    pub fn show(&self, host: &Element, look: Look) {
        let inner = &self.0;
        let mounted = inner.canvas.parent_element().as_ref() == Some(host);
        if !mounted {
            inner.hover.set(false);
            inner.drag.set(None);
            let _ = host.append_child(&inner.canvas);
        }
        let old = inner.look.replace(look);
        if old != look || inner.size.get() == (0, 0) {
            let _ = print(&inner.print, look);
            let _ = inner
                .gl
                .tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_html_canvas_element(
                    Gl::TEXTURE_2D,
                    0,
                    Gl::RGBA as i32,
                    2048,
                    500,
                    0,
                    Gl::RGBA,
                    Gl::UNSIGNED_BYTE,
                    &inner.print,
                );
            inner.gl.generate_mipmap(Gl::TEXTURE_2D);
        }
        if !mounted || old != look {
            inner.queue();
        }
    }
}

impl Inner {
    fn queue(&self) {
        if !self.queued.replace(true)
            && let Some(frame) = &*self.frame.borrow()
        {
            let _ = self.window.request_animation_frame(frame);
        }
    }

    fn draw(&self, now: f64) {
        let (w, h) = (self.canvas.client_width(), self.canvas.client_height());
        if w <= 0 || h <= 0 {
            return;
        }
        // Beyond two device pixels nothing more can be seen here.
        let ratio = self.window.device_pixel_ratio().clamp(1., 2.);
        let size = ((f64::from(w) * ratio) as u32, (f64::from(h) * ratio) as u32);
        if self.size.replace(size) != size {
            self.canvas.set_width(size.0);
            self.canvas.set_height(size.1);
        }
        let (gl, at) = (&self.gl, &self.uniforms);
        let (pose, look) = (self.pose.get(), self.look.get());
        let moving = self.drag.get().is_some();
        gl.viewport(0, 0, size.0 as i32, size.1 as i32);
        gl.clear_color(0., 0., 0., 0.);
        gl.clear(Gl::COLOR_BUFFER_BIT);
        gl.uniform2f(at.size.as_ref(), size.0 as f32, size.1 as f32);
        gl.uniform2f(
            at.angle.as_ref(),
            pose.yaw.to_radians() as f32,
            pose.pitch.to_radians() as f32,
        );
        let on = look.links.map(|on| f32::from(u8::from(on)));
        gl.uniform4f(at.links.as_ref(), on[0], on[1], on[2], on[3]);
        let quality = if moving {
            0.
        } else if self.hover.get() {
            1.
        } else {
            2.
        };
        gl.uniform1f(at.quality.as_ref(), quality);
        gl.uniform1f(at.dark.as_ref(), if look.dark { 1. } else { 0. });
        // A tall frame needs more distance to keep the antennas inside.
        let aspect = f64::from(size.0) / f64::from(size.1);
        gl.uniform1f(at.distance.as_ref(), (92. * (1.12 / aspect).max(1.)) as f32);
        gl.uniform1f(at.flow.as_ref(), (now / 1600. % 1.) as f32);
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
            "res", "rot", "link", "quality", "dark", "dist0", "flow", "pick",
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
        assert_eq!(pose.pitch, 80.);
        assert_eq!(pose.turned(0., -500.).pitch, -4.);
        assert_eq!(pose.key("Home"), Some(HOME));
        assert_eq!(pose.key("Tab"), None);
    }
}
