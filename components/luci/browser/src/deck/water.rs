//! Particles running through the topology's pipes. Each one is a fixed row in
//! a buffer and moves in the vertex shader, so a frame is one number and one
//! draw call however many there are.

use super::gl;
use super::topology::{Edge, girth};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use web_sys::{Element, HtmlCanvasElement, WebGl2RenderingContext as Gl, WebGlProgram, Window};

const VERTEX: &str = "#version 300 es
layout(location=0) in vec4 ends; layout(location=1) in vec4 run; layout(location=2) in vec2 kind;
uniform vec2 size; uniform float time; uniform float scale; out vec2 look;
void main(){
  float t=fract(run.x+time*run.z); if(kind.x>.5) t=1.-t;
  float m=(ends.x+ends.z)*.5; vec2 a=ends.xy,b=vec2(m,ends.y),c=vec2(m,ends.w),d=ends.zw; float s=1.-t;
  vec2 p=s*s*s*a+3.*s*s*t*b+3.*s*t*t*c+t*t*t*d;
  vec2 v=normalize(3.*s*s*(b-a)+6.*s*t*(c-b)+3.*t*t*(d-c)+vec2(1e-4,0));
  p+=vec2(-v.y,v.x)*(run.y+sin((t*7.+run.x*40.)*3.1416)*.8);
  gl_Position=vec4(p.x/size.x*2.-1.,1.-p.y/size.y*2.,0,1); gl_PointSize=run.w*scale;
  look=vec2(kind.x,kind.y*smoothstep(0.,.05,t)*(1.-smoothstep(.95,1.,t)));
}";
const FRAGMENT: &str = "#version 300 es
precision mediump float; in vec2 look; uniform vec3 up; uniform vec3 down; out vec4 color;
void main(){ float a=look.y*(1.-smoothstep(.28,.5,length(gl_PointCoord-.5))); color=vec4((look.x>.5?up:down)*a,a); }";
/// Floats per particle: two ends, phase, lane, speed, size, direction, alpha.
const STRIDE: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Drop {
    phase: f32,
    lane: f32,
    speed: f32,
    size: f32,
    up: bool,
    alpha: f32,
}

/// Same number, same fraction: a redraw must not reshuffle the water.
fn scatter(seed: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995;
    x ^= x >> 15;
    x = x.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    x = x.wrapping_mul(0xc2b2_ae35);
    x ^= x >> 16;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

fn length(edge: &Edge) -> f64 {
    (edge.to.0 - edge.from.0).hypot(edge.to.1 - edge.from.1)
}

/// The water of one pipe. `old` keeps every particle where it is now.
fn fill(edge: &Edge, old: &[Drop]) -> Vec<Drop> {
    if !edge.live {
        return Vec::new();
    }
    let bits = edge.down + edge.up;
    let level = ((bits.max(1.).log10() - 3.) / 6.).clamp(0., 1.);
    let room = girth(edge) / 2. - 1.;
    let long = length(edge);
    let count = (long * room / (9. - 6. * level)).clamp(24., 2400.) as u32;
    // A download without any upload still acknowledges: keep both visible.
    let share = if bits > 0. {
        (edge.up / bits).clamp(0.12, 0.88)
    } else {
        0.5
    };
    let speed = (16. + 130. * level) / long.max(1.);
    (0..count)
        .map(|n| {
            let r = |salt: u32| scatter(n * 7 + salt);
            Drop {
                phase: old.get(n as usize).map_or(r(1), |d| d.phase),
                lane: ((r(2) + r(3)) as f64 - 1.) as f32 * room as f32,
                speed: (speed * (0.7 + 0.6 * f64::from(r(4)))) as f32,
                size: 1.1 + 1.0 * r(5),
                up: f64::from(r(6)) < share,
                alpha: (0.35 + 0.6 * level) as f32,
            }
        })
        .collect()
}

struct Inner {
    window: Window,
    canvas: HtmlCanvasElement,
    gl: Gl,
    program: WebGlProgram,
    pipes: RefCell<HashMap<String, Vec<Drop>>>,
    count: Cell<i32>,
    size: Cell<(f64, f64)>,
    /// Page time in seconds at which the phases were last settled.
    origin: Cell<f64>,
    still: bool,
    frame: RefCell<Option<js_sys::Function>>,
}

#[derive(Clone)]
pub struct Water(Rc<Inner>);

fn seconds(window: &Window) -> f64 {
    window.performance().map_or(0., |p| p.now() / 1000.)
}

impl Water {
    pub fn new(window: &Window, canvas: &Element) -> Option<Self> {
        let canvas: HtmlCanvasElement = canvas.clone().dyn_into().ok()?;
        let gl = gl::context(&canvas)?;
        let program = gl::program(&gl, VERTEX, FRAGMENT)
            .map_err(|error| web_sys::console::warn_1(&error))
            .ok()?;
        gl.use_program(Some(&program));
        gl.bind_buffer(Gl::ARRAY_BUFFER, gl.create_buffer().as_ref());
        for (n, (size, at)) in [(4, 0), (4, 4), (2, 8)].into_iter().enumerate() {
            gl.enable_vertex_attrib_array(n as u32);
            gl.vertex_attrib_pointer_with_i32(
                n as u32,
                size,
                Gl::FLOAT,
                false,
                (STRIDE * 4) as i32,
                at * 4,
            );
        }
        gl.enable(Gl::BLEND);
        gl.blend_func(Gl::ONE, Gl::ONE_MINUS_SRC_ALPHA);
        let still = window
            .match_media("(prefers-reduced-motion: reduce)")
            .ok()
            .flatten()
            .is_some_and(|m| m.matches());
        let water = Self(Rc::new(Inner {
            origin: Cell::new(seconds(window)),
            window: window.clone(),
            canvas,
            gl,
            program,
            pipes: RefCell::default(),
            count: Cell::default(),
            size: Cell::default(),
            still,
            frame: RefCell::default(),
        }));
        let weak = Rc::downgrade(&water.0);
        let frame = Closure::<dyn FnMut()>::new(move || {
            // A canvas taken out of the page ends the loop with it.
            if let Some(inner) = weak.upgrade().filter(|i| i.canvas.is_connected()) {
                inner.draw();
                if !inner.still {
                    inner.queue();
                }
            }
        });
        *water.0.frame.borrow_mut() = Some(frame.into_js_value().unchecked_into());
        water.0.queue();
        Some(water)
    }

    pub fn owns(&self, canvas: &Element) -> bool {
        self.0.canvas.is_same_node(Some(canvas))
    }

    pub fn update(&self, edges: &[Edge], width: f64, height: f64, dark: bool) {
        let inner = &self.0;
        let now = seconds(&inner.window);
        let passed = (now - inner.origin.replace(now)) as f32;
        let mut pipes = inner.pipes.borrow_mut();
        for drops in pipes.values_mut() {
            for drop in drops {
                drop.phase = (drop.phase + passed * drop.speed).fract();
            }
        }
        let mut next = HashMap::new();
        let mut rows: Vec<f32> = Vec::new();
        for edge in edges {
            let key = format!(
                "{:.0},{:.0}-{:.0},{:.0}",
                edge.from.0, edge.from.1, edge.to.0, edge.to.1
            );
            let drops = fill(edge, pipes.get(&key).map_or(&[], Vec::as_slice));
            for d in &drops {
                rows.extend([
                    edge.from.0 as f32,
                    edge.from.1 as f32,
                    edge.to.0 as f32,
                    edge.to.1 as f32,
                    d.phase,
                    d.lane,
                    d.speed,
                    d.size,
                    f32::from(u8::from(d.up)),
                    d.alpha,
                ]);
            }
            next.insert(key, drops);
        }
        *pipes = next;
        inner.count.set((rows.len() / STRIDE) as i32);
        let gl = &inner.gl;
        let data = js_sys::Float32Array::from(rows.as_slice());
        gl.buffer_data_with_array_buffer_view(Gl::ARRAY_BUFFER, &data, Gl::DYNAMIC_DRAW);
        // Browsers cap a canvas; a tall tree gives up sharpness, not water.
        let ratio = inner
            .window
            .device_pixel_ratio()
            .clamp(1., 2.)
            .min(4096. / width.max(height));
        if inner.size.replace((width, height)) != (width, height) {
            inner.canvas.set_width((width * ratio) as u32);
            inner.canvas.set_height((height * ratio) as u32);
        }
        let at = |name| gl.get_uniform_location(&inner.program, name);
        gl.viewport(
            0,
            0,
            inner.canvas.width() as i32,
            inner.canvas.height() as i32,
        );
        gl.uniform2f(at("size").as_ref(), width as f32, height as f32);
        gl.uniform1f(at("scale").as_ref(), ratio as f32 * 1.15);
        let (up, down) = if dark {
            ([0.36, 0.62, 1.], [0.33, 0.87, 0.52])
        } else {
            ([0.1, 0.42, 0.95], [0.05, 0.62, 0.3])
        };
        gl.uniform3f(at("up").as_ref(), up[0], up[1], up[2]);
        gl.uniform3f(at("down").as_ref(), down[0], down[1], down[2]);
        if inner.still {
            inner.queue();
        }
    }
}

impl Inner {
    fn queue(&self) {
        if let Some(frame) = &*self.frame.borrow() {
            let _: Result<i32, JsValue> = self.window.request_animation_frame(frame);
        }
    }
    fn draw(&self) {
        let gl = &self.gl;
        gl.clear_color(0., 0., 0., 0.);
        gl.clear(Gl::COLOR_BUFFER_BIT);
        let time = gl.get_uniform_location(&self.program, "time");
        gl.uniform1f(
            time.as_ref(),
            (seconds(&self.window) - self.origin.get()) as f32,
        );
        gl.draw_arrays(Gl::POINTS, 0, self.count.get());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(down: f64, up: f64, live: bool) -> Edge {
        Edge {
            from: (0., 0.),
            to: (280., 90.),
            down,
            up,
            live,
        }
    }

    #[test]
    fn more_traffic_means_more_and_faster_water() {
        let calm = fill(&edge(2000., 1000., true), &[]);
        let busy = fill(&edge(9e7, 1e6, true), &[]);
        assert!(busy.len() > calm.len() * 2);
        let speed = |d: &[Drop]| d.iter().map(|d| d.speed).sum::<f32>() / d.len() as f32;
        assert!(speed(&busy) > speed(&calm) * 2.);
        assert!(fill(&edge(9e7, 0., false), &[]).is_empty());
    }

    #[test]
    fn both_directions_stay_visible_and_inside_the_pipe() {
        let drops = fill(&edge(1e8, 0., true), &[]);
        assert!(drops.iter().any(|d| d.up) && drops.iter().any(|d| !d.up));
        let room = girth(&edge(1e8, 0., true)) as f32 / 2.;
        assert!(drops.iter().all(|d| d.lane.abs() < room));
    }

    #[test]
    fn a_refresh_keeps_every_particle_where_it_is() {
        let mut old = fill(&edge(1e6, 1e5, true), &[]);
        for (n, drop) in old.iter_mut().enumerate() {
            drop.phase = n as f32 / 1000.;
        }
        let new = fill(&edge(3e6, 1e5, true), &old);
        assert!(new.iter().zip(&old).all(|(a, b)| a.phase == b.phase));
    }
}
