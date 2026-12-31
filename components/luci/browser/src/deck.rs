//! The console views. One document holds all six: a view is a pure function
//! of the last snapshot and the choices made on the page, and is merged into
//! the DOM so that focus, scrolling, canvases and text being typed survive a
//! refresh. Opening another view asks the router for nothing.

mod clients;
mod draw;
mod gl;
mod hardware;
mod home;
mod kind;
mod merge;
mod model;
mod radio;
mod state;
mod timeline;
mod topology;
mod view;
mod wan;
mod water;

use crate::json::{self, Json};
use crate::listen;
use crate::status::{self, Poll};
use model::{Look, Model};
use state::{Band, Board, num, text};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use view::{Scene, Sort, Ui};
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use web_sys::{
    Document, Element, Event, HtmlElement, HtmlInputElement, HtmlSelectElement, MouseEvent,
    PointerEvent, UrlSearchParams, WheelEvent, Window, XmlHttpRequest,
};

const LIVE: i32 = 3000;
/// Seconds between complete snapshots, round trips and log reads.
const FULL: f64 = 30.;
const PROBE: f64 = 60.;
const LOG: f64 = 60.;
const ROUTE: &str = "/cgi-bin/luci/admin/status/overview";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Camera {
    /// Refit after a live filter changes the size of the tree, until a pan or zoom.
    auto_fit: bool,
    x: f64,
    y: f64,
    k: f64,
}

impl Camera {
    /// Fit the tree in the frame with a small margin on each side.
    fn fit(world: (f64, f64), frame: (f64, f64)) -> Self {
        let k = ((frame.0 - 40.) / world.0)
            .min((frame.1 - 40.) / world.1)
            .clamp(0.45, 1.35);
        Self {
            auto_fit: true,
            x: (frame.0 - world.0 * k) / 2.,
            // A tall tree starts at its top.
            y: ((frame.1 - world.1 * k) / 2.).max(12.),
            k,
        }
    }
    /// Zoom while the point under the pointer stays where it is.
    fn zoom(self, at: (f64, f64), by: f64) -> Self {
        let k = (self.k * by).clamp(0.3, 2.5);
        let ratio = k / self.k;
        Self {
            auto_fit: false,
            x: at.0 - (at.0 - self.x) * ratio,
            y: at.1 - (at.1 - self.y) * ratio,
            k,
        }
    }
}

struct App {
    window: Window,
    doc: Document,
    root: Element,
    zh: bool,
    probes: bool,
    events: bool,
    poll: Rc<Poll>,
    board: RefCell<Board>,
    ui: RefCell<Ui>,
    full_at: Cell<f64>,
    probed_at: Cell<f64>,
    logged_at: Cell<f64>,
    model: OnceCell<Option<Model>>,
    water: RefCell<Option<water::Water>>,
    plot: RefCell<draw::RatePlot>,
    camera: Cell<Option<Camera>>,
    /// Pointer position of a pan, and whether it has moved.
    pan: Cell<Option<(f64, f64, bool)>>,
    hover: RefCell<Option<(String, f64)>>,
}

fn chart_span(chart: &Element) -> f64 {
    chart
        .get_attribute("data-span")
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(300.)
}

fn now() -> f64 {
    js_sys::Date::now() / 1000.
}

/// Views which share one entry of the main navigation.
fn family(view: &str) -> &'static [&'static str] {
    match view {
        "home" => &["home"],
        "hardware" | "radio" => &["hardware", "radio"],
        "topology" => &["topology"],
        "clients" => &["clients"],
        "timeline" => &["timeline"],
        _ => &[],
    }
}

/// Mark the open view in the rail and show its neighbours as tabs.
pub fn navigate(doc: &Document, view: &str) -> Result<(), JsValue> {
    let all = family(view);
    let rail = doc.query_selector_all("#rail a[data-deck-view],#rail a[data-group='0']")?;
    for i in 0..rail.length() {
        let Some(link) = rail.item(i).and_then(|n| n.dyn_into::<Element>().ok()) else {
            continue;
        };
        let target = link
            .get_attribute("data-deck-view")
            .unwrap_or_else(|| "home".into());
        if all.first() == Some(&target.as_str()) {
            link.set_attribute("aria-current", "true")?;
        } else {
            link.remove_attribute("aria-current")?;
        }
    }
    let tabs = doc.query_selector_all("#modules a[data-deck-tab]")?;
    for i in 0..tabs.length() {
        let Some(link) = tabs.item(i).and_then(|n| n.dyn_into::<Element>().ok()) else {
            continue;
        };
        let target = link.get_attribute("data-deck-tab").unwrap_or_default();
        if all.contains(&target.as_str()) {
            link.set_attribute("data-shown", "")?;
        } else {
            link.remove_attribute("data-shown")?;
        }
        if target == view {
            link.set_attribute("aria-current", "page")?;
        } else {
            link.remove_attribute("aria-current")?;
        }
    }
    if let Some(bar) = doc.get_element_by_id("modules") {
        if all.len() > 1 {
            bar.set_attribute("data-paired", "")?;
        } else {
            bar.remove_attribute("data-paired")?;
        }
    }
    Ok(())
}

fn get(
    window: &Window,
    kind: &str,
    timeout: u32,
    done: impl FnOnce(Option<Json>) + 'static,
) -> Result<(), JsValue> {
    let xhr = XmlHttpRequest::new()?;
    xhr.open("GET", &format!("{ROUTE}?data={kind}"))?;
    xhr.set_timeout(timeout);
    let reply = xhr.clone();
    let window = window.clone();
    let end = Closure::<dyn FnMut(Event)>::once(move |_| {
        if reply.status() == Ok(403)
            && reply
                .get_response_header("x-luci-login-required")
                .ok()
                .flatten()
                .is_some()
        {
            // The session ended: the reload shows the sign-in form.
            let _ = window.location().reload();
            return;
        }
        let data = (reply.status() == Ok(200))
            .then(|| reply.response_text().ok().flatten())
            .flatten()
            .and_then(|text| json::parse(&text).ok());
        done(data);
    });
    xhr.set_onloadend(Some(end.as_ref().unchecked_ref()));
    xhr.send()?;
    let _ = end.into_js_value();
    Ok(())
}

impl App {
    fn dark(&self) -> bool {
        self.doc
            .document_element()
            .and_then(|root| root.get_attribute("data-darkmode"))
            .map_or_else(
                || {
                    self.window
                        .match_media("(prefers-color-scheme: dark)")
                        .ok()
                        .flatten()
                        .is_some_and(|m| m.matches())
                },
                |v| v == "true",
            )
    }

    fn frame(&self, selector: &str) -> Option<HtmlElement> {
        self.root.query_selector(selector).ok()??.dyn_into().ok()
    }

    fn render(&self) -> Result<(), JsValue> {
        let board = self.board.borrow();
        let ui = self.ui.borrow();
        let clients = board.clients();
        let scene = Scene {
            board: &board,
            clients: &clients,
            ui: &ui,
            zh: self.zh,
            events: self.events,
            probes: self.probes,
        };
        if let Some(bar) = self.doc.get_element_by_id("indicators") {
            let sensor = match self.doc.get_element_by_id("dk-thermal") {
                Some(a) => a,
                None => {
                    let link = self.doc.create_element("a")?;
                    link.set_id("dk-thermal");
                    link.set_attribute("href", "?view=hardware")?;
                    link.set_attribute("title", scene.t("View hardware", "查看硬件与温度"))?;
                    bar.insert_before(&link, bar.first_child().as_ref())?;
                    link
                }
            };
            let temperature = board
                .temperature("cpu_thermal")
                .map(|n| format!("{n:.0}°C"));
            let power = board.watts().map(|n| format!("{n:.1} W"));
            let readings = temperature
                .into_iter()
                .chain(power)
                .collect::<Vec<_>>()
                .join("  ");
            sensor.set_text_content(Some(&readings));
        }
        let mut layout = None;
        let html = match ui.view.as_str() {
            "hardware" => hardware::render(&scene),
            "radio" => radio::render(&scene),
            "clients" => clients::render(&scene),
            "timeline" => timeline::render(&scene),
            "topology" => {
                let (html, tree) = topology::render(&scene);
                layout = Some(tree);
                html
            }
            _ => home::render(&scene),
        };
        merge::into(&self.doc, &self.root, &format!("{}{html}", kind::DEFS))?;
        if let Some(host) = self.frame("[data-model]") {
            self.picture(&host, &scene);
        }
        if let Some(tree) = layout
            && let (Some(canvas), Some(map)) =
                (self.frame("[data-water]"), self.frame("[data-map]"))
        {
            let mut water = self.water.borrow_mut();
            if water.as_ref().is_none_or(|w| !w.owns(&canvas)) {
                *water = water::Water::new(&self.window, &canvas);
                // Without WebGL the pipes themselves show the direction.
                self.root
                    .toggle_attribute_with_force("data-dry", water.is_none())?;
            }
            if let Some(water) = &*water {
                water.update(&tree.edges, tree.width, tree.height, self.dark());
            }
            if !ui.narrow && self.camera.get().is_none_or(|c| c.auto_fit) {
                let size = (
                    f64::from(map.client_width()),
                    f64::from(map.client_height()),
                );
                self.camera
                    .set(Some(Camera::fit((tree.width, tree.height), size)));
            }
            self.aim();
        }
        self.draw_rates()?;
        Ok(())
    }

    fn draw_rates(&self) -> Result<(), JsValue> {
        if let Some(chart) = self.frame(".dk-duplex")
            && let Some(key) = chart.get_attribute("data-chart")
            && let Some(paths) = chart.query_selector("g[data-keep]")?
            && let Some(series) = self.board.borrow().series(&key)
        {
            let plot = draw::RatePlot::new(
                series.points(),
                series.last().at,
                chart_span(&chart),
                chart.client_width(),
            );
            let shift = plot.advance(&self.plot.borrow(), chart_span(&chart));
            let bars = plot.paths(chart.has_attribute("data-reverse"));
            if shift > 0. && key == "wan" {
                paths.set_inner_html(&format!(
                    r#"<g class="dk-roll" style="--advance:{shift:.3}%">{bars}</g>"#
                ));
            } else {
                paths.set_inner_html(&bars);
            }
            *self.plot.borrow_mut() = plot;
        }
        self.reading()
    }

    /// The drawn router, or a plain picture for a board it does not depict.
    fn picture(&self, host: &Element, scene: &Scene<'_>) {
        if !model::supported(scene.board.base()) {
            if !matches!(host.query_selector(".dk-art:not(.dk-ax-icon)"), Ok(Some(_))) {
                host.set_inner_html(&kind::Kind::Router.art());
            }
            return;
        }
        let lamp = model::Lamp::read(scene.board.base());
        let slot = self.model.get_or_init(|| {
            let label = scene.t(
                "AX3000T. Drag or use arrow keys to turn, tap or press Enter to flip, double-click or Home to reset.",
                "AX3000T，拖动或用方向键旋转，轻点或回车切换正背面，双击或 Home 复位",
            );
            Model::new(&self.window, &self.doc, label)
        });
        let Some(model) = slot else {
            host.set_inner_html(&lamp.icon());
            return;
        };
        let ports = scene.board.ports();
        let find = |name: &str| model::JACKS.iter().position(|jack| *jack == name);
        let mut look = Look {
            dark: self.dark(),
            lamp,
            picked: (scene.ui.view == "hardware")
                .then(|| hardware::selected(scene, &ports))
                .flatten()
                .and_then(|port| find(&port.name)),
            ..Look::default()
        };
        for port in ports.iter().filter(|p| p.up()) {
            if let Some(n) = find(&port.name) {
                look.links[n] = true;
            }
        }
        model.show(host, look);
    }

    fn aim(&self) {
        if let (Some(camera), Some(world)) = (self.camera.get(), self.frame("[data-world]")) {
            let _ = world.style().set_property(
                "transform",
                &format!(
                    "translate({:.1}px,{:.1}px) scale({:.3})",
                    camera.x, camera.y, camera.k
                ),
            );
        }
    }

    fn open(&self, view: &str) -> Result<(), JsValue> {
        self.ui.borrow_mut().view = view.to_owned();
        self.camera.set(None);
        *self.hover.borrow_mut() = None;
        self.root.set_inner_html("");
        self.root.set_attribute("data-deck", view)?;
        navigate(&self.doc, view)?;
        self.render()?;
        self.window.scroll_to_with_x_and_y(0., 0.);
        Ok(())
    }

    fn go(self: &Rc<Self>, view: &str) -> Result<(), JsValue> {
        if self.ui.borrow().view != view {
            self.window.history()?.push_state_with_url(
                &JsValue::NULL,
                "",
                Some(&format!("{ROUTE}?view={view}")),
            )?;
        }
        self.open(view)?;
        self.extra();
        Ok(())
    }

    fn ingest(&self, data: Json) {
        if let Some(hosts) = data.get("hosts")
            && let Some(group) = self.doc.get_element_by_id("find-clients")
        {
            let _ = group.set_attribute("data-hosts", &hosts.to_compact());
        }
        self.board.borrow_mut().ingest(data);
    }

    fn tick(self: &Rc<Self>) {
        if !self.poll.request(false) {
            return;
        }
        let complete =
            now() - self.full_at.get() > FULL || self.board.borrow().base().get("hosts").is_none();
        let app = self.clone();
        let sent = get(
            &self.window,
            if complete { "full" } else { "live" },
            10_000,
            move |data| {
                if !app.poll.finish() {
                    return;
                }
                if let Some(data) = data {
                    if complete {
                        app.full_at.set(now());
                    }
                    app.ingest(data);
                    let _ = app.root.remove_attribute("data-stale");
                } else {
                    let _ = app.root.set_attribute(
                        "data-stale",
                        if app.zh {
                            "刷新失败，当前显示上次采样"
                        } else {
                            "Refresh failed. Showing the last sample."
                        },
                    );
                }
                let _ = app.render();
            },
        );
        if sent.is_err() {
            self.poll.finish();
        }
        self.extra();
    }

    /// Slower questions, asked only by the view which shows the answer.
    fn extra(self: &Rc<Self>) {
        if self.doc.hidden() || self.poll.paused() {
            return;
        }
        let view = self.ui.borrow().view.clone();
        if self.probes && view == "home" && now() - self.probed_at.get() > PROBE {
            self.probed_at.set(now());
            let app = self.clone();
            let _ = get(&self.window, "latency", 15_000, move |data| {
                if app.doc.hidden() || app.poll.paused() {
                    app.probed_at.set(0.);
                    return;
                }
                let Some(data) = data else { return };
                app.board.borrow_mut().latency = data
                    .as_array()
                    .unwrap_or_default()
                    .iter()
                    .map(|row| {
                        (
                            text(row, "id").to_owned(),
                            num(row, "us").map(|n| n / 1000.),
                        )
                    })
                    .collect();
                let _ = app.render();
            });
        }
        if self.events
            && now() - self.logged_at.get() > LOG
            && (view == "timeline" || view == "home" && wan::needs_log(&self.board.borrow()))
        {
            self.logged_at.set(now());
            let app = self.clone();
            let _ = get(&self.window, "events", 20_000, move |data| {
                if app.doc.hidden() || app.poll.paused() {
                    app.logged_at.set(0.);
                    return;
                }
                if data.is_some() {
                    app.board.borrow_mut().history = data;
                    let _ = app.render();
                }
            });
        }
    }

    /// Ask one radio at a time: two scans at once would silence both bands.
    fn scan(self: &Rc<Self>, mut left: Vec<String>) {
        let Some(device) = left.pop() else {
            self.ui.borrow_mut().scanning = false;
            let _ = self.render();
            return;
        };
        let body = crate::channel::scan(&device);
        let app = self.clone();
        let sent = crate::post_as(
            "/cgi-bin/luci/admin/ubus",
            "application/json",
            &body,
            30_000,
            move |code, reply| {
                if code == 200
                    && let Ok(data) = json::parse(&reply)
                    && let Some(result) = data
                        .as_array()
                        .and_then(|a| a.first())
                        .and_then(|r| r.get("result"))
                        .and_then(Json::as_array)
                        .and_then(|r| r.get(1))
                {
                    app.board.borrow_mut().scans.insert(device, result.clone());
                }
                app.scan(left);
            },
        );
        if sent.is_err() {
            self.ui.borrow_mut().scanning = false;
        }
    }

    fn act(self: &Rc<Self>, command: &str) -> Result<(), JsValue> {
        let (verb, value) = command.split_once(':').unwrap_or((command, ""));
        let own = |value: &str| value.to_owned();
        match verb {
            "view" => return self.go(value),
            "client" => {
                let mut ui = self.ui.borrow_mut();
                ui.open = own(value);
                ui.filter = "all".into();
                ui.query.clear();
                drop(ui);
                self.go("clients")?;
                let row = format!(r#"[data-key="{value}"]"#);
                if let Some(row) = self.root.query_selector(&row)? {
                    row.scroll_into_view_with_bool(false);
                }
                return Ok(());
            }
            "history" => {
                self.ui.borrow_mut().device = own(value);
                return self.go("timeline");
            }
            "scan" => {
                let radios = self.board.borrow().radios();
                self.ui.borrow_mut().scanning = true;
                self.scan(radios.into_iter().filter(|r| r.up).map(|r| r.dev).collect());
            }
            "zoom" => {
                if let (Some(camera), Some(map)) = (self.camera.get(), self.frame("[data-map]")) {
                    let middle = (
                        f64::from(map.client_width()) / 2.,
                        f64::from(map.client_height()) / 2.,
                    );
                    self.camera.set(match value {
                        "in" => Some(camera.zoom(middle, 1.25)),
                        "out" => Some(camera.zoom(middle, 0.8)),
                        _ => None,
                    });
                }
            }
            _ => {
                let mut ui = self.ui.borrow_mut();
                match verb {
                    "sensor" => ui.sensor = own(value),
                    "port" => {
                        ui.port = own(value);
                        if let Some(Some(model)) = self.model.get() {
                            model.angle("rear");
                        }
                    }
                    "angle" => {
                        if let Some(Some(model)) = self.model.get() {
                            model.angle(value);
                        }
                        return Ok(());
                    }
                    "filter" => ui.filter = own(value),
                    "open" => {
                        ui.open = if ui.open == value {
                            String::new()
                        } else {
                            own(value)
                        }
                    }
                    "band" => {
                        ui.band = [Band::Two, Band::Five, Band::Six]
                            .into_iter()
                            .find(|b| b.name() == value)
                            .unwrap_or(Band::Five);
                    }
                    "group" => ui.by_kind = value == "kind",
                    "scope" => {
                        ui.scope = [Band::Wired, Band::Two, Band::Five, Band::Six]
                            .into_iter()
                            .find(|b| b.name() == value);
                    }
                    "map-filters" => ui.map_filters = !ui.map_filters,
                    "online" => ui.show_online = !ui.show_online,
                    "offline" => ui.show_offline = !ui.show_offline,
                    "active" => ui.active_only = !ui.active_only,
                    "fold" | "unfold" if !value.is_empty() => {
                        ui.expanded.insert(own(value), verb == "unfold");
                    }
                    "map-all" => {
                        let board = self.board.borrow();
                        let clients = board.clients();
                        let groups = topology::groups(&Scene {
                            board: &board,
                            clients: &clients,
                            ui: &ui,
                            zh: self.zh,
                            events: false,
                            probes: false,
                        });
                        ui.expanded = groups
                            .into_iter()
                            .map(|g| (g.key, value == "show"))
                            .collect();
                    }
                    "day" => {
                        ui.day = own(value);
                        ui.moment.clear();
                    }
                    "events" => ui.events = own(value),
                    "device" => ui.device = own(value),
                    "moment" => {
                        ui.moment = if ui.moment == value {
                            String::new()
                        } else {
                            own(value)
                        }
                    }
                    _ => return Ok(()),
                }
                if matches!(verb, "scope" | "online" | "offline" | "active") {
                    ui.expanded.clear();
                }
                if ui.view == "topology" {
                    self.camera.set(None);
                }
            }
        }
        self.render()
    }

    fn click(self: &Rc<Self>, event: &Event) -> Result<(), JsValue> {
        let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return Ok(());
        };
        let plain = event.dyn_ref::<MouseEvent>().is_none_or(|e| {
            !(e.ctrl_key() || e.meta_key() || e.shift_key() || e.alt_key()) && e.button() == 0
        });
        // A link opened in a new tab is an ordinary address.
        if !plain {
            return Ok(());
        }
        if let Some(link) = target
            .closest("#rail a[data-deck-view],#modules a[data-deck-tab],#rail a[data-group='0']")?
        {
            let view = link
                .get_attribute("data-deck-view")
                .or_else(|| link.get_attribute("data-deck-tab"))
                .unwrap_or_else(|| "home".into());
            event.prevent_default();
            return self.go(&view);
        }
        if let Some(mac) = target
            .closest("a[data-deck-client]")?
            .and_then(|a| a.get_attribute("data-deck-client"))
        {
            event.prevent_default();
            return self.act(&format!("client:{mac}"));
        }
        if target.closest("#dk-thermal")?.is_some() {
            event.prevent_default();
            return self.go("hardware");
        }
        if target.closest("#mode")?.is_some() {
            return self.render();
        }
        if !self.root.contains(Some(&target)) {
            return Ok(());
        }
        // The end of a pan is not a click on the device below it.
        if self.pan.replace(None).is_some_and(|(_, _, moved)| moved) {
            event.prevent_default();
            return Ok(());
        }
        if let Some(node) = target.closest("[data-act]")? {
            event.prevent_default();
            return self.act(&node.get_attribute("data-act").unwrap_or_default());
        }
        Ok(())
    }

    fn input(&self, event: &Event) -> Result<(), JsValue> {
        let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return Ok(());
        };
        match target.get_attribute("data-input").as_deref() {
            Some(action @ ("query" | "map-query")) => {
                if let Some(field) = target.dyn_ref::<HtmlInputElement>() {
                    if action == "map-query" {
                        let mut ui = self.ui.borrow_mut();
                        ui.map_query = field.value();
                        ui.expanded.clear();
                        self.camera.set(None);
                    } else {
                        self.ui.borrow_mut().query = field.value();
                    }
                }
            }
            Some("sort") => {
                if let Some(field) = target.dyn_ref::<HtmlSelectElement>() {
                    self.ui.borrow_mut().sort = match field.value().as_str() {
                        "rate" => Sort::Rate,
                        "signal" => Sort::Signal,
                        "name" => Sort::Name,
                        "address" => Sort::Address,
                        _ => Sort::Total,
                    };
                }
            }
            _ => return Ok(()),
        }
        self.render()
    }

    fn pointer(&self, event: &PointerEvent) -> Result<(), JsValue> {
        let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return Ok(());
        };
        let at = (f64::from(event.client_x()), f64::from(event.client_y()));
        match event.type_().as_str() {
            "pointerdown" => {
                self.pan.set(None);
                if event.button() == 0 && target.closest("[data-map=free]")?.is_some() {
                    self.pan.set(Some((at.0, at.1, false)));
                }
            }
            "pointermove" => {
                if let Some((x, y, moved)) = self.pan.get().filter(|_| event.buttons() == 1) {
                    if !moved && (at.0 - x).hypot(at.1 - y) < 4. {
                        return Ok(());
                    }
                    self.pan.set(Some((at.0, at.1, true)));
                    if let Some(mut camera) = self.camera.get() {
                        camera.auto_fit = false;
                        camera.x += at.0 - x;
                        camera.y += at.1 - y;
                        self.camera.set(Some(camera));
                        self.aim();
                    }
                    return Ok(());
                }
            }
            "pointerleave" | "pointercancel" | "pointerup" => {
                if event.type_() != "pointerup" || event.pointer_type() != "mouse" {
                    *self.hover.borrow_mut() = None;
                    self.probe();
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
        let chart = target.closest("[data-chart]")?;
        *self.hover.borrow_mut() = chart.as_ref().map(|chart| {
            let frame = chart.get_bounding_client_rect();
            (
                chart.get_attribute("data-chart").unwrap_or_default(),
                ((at.0 - frame.left()) / frame.width().max(1.)).clamp(0., 1.),
            )
        });
        self.probe();
        Ok(())
    }

    /// The reading under the pointer, on whichever chart it is.
    fn probe(&self) {
        let _ = self.reading();
    }

    fn reading(&self) -> Result<(), JsValue> {
        let hover = self.hover.borrow();
        let charts = self.root.query_selector_all("[data-chart]")?;
        for i in 0..charts.length() {
            let Some(chart) = charts.item(i).and_then(|n| n.dyn_into::<Element>().ok()) else {
                continue;
            };
            let key = chart.get_attribute("data-chart").unwrap_or_default();
            let (Some(line), Some(tip)) = (
                chart.query_selector(".dk-probe")?,
                chart.query_selector(".dk-tip")?,
            ) else {
                continue;
            };
            let span = chart_span(&chart);
            let board = self.board.borrow();
            let sample = hover
                .as_ref()
                .filter(|(name, _)| *name == key)
                .and_then(|(_, x)| {
                    if chart.class_list().contains("dk-duplex") {
                        return self.plot.borrow().reading(*x);
                    }
                    let series = board.series(&key)?;
                    let end = series.last().at;
                    let want = end - span * (1. - x);
                    let near = series
                        .points()
                        .min_by(|a, b| (a.at - want).abs().total_cmp(&(b.at - want).abs()))?;
                    if end - near.at > span
                        || (key.starts_with("temp:") && (near.at - want).abs() > 2.)
                    {
                        return None;
                    }
                    Some(draw::Reading {
                        first: near.at,
                        point: *near,
                        x: 1. - (end - near.at) / span,
                    })
                });
            let Some(sample) = sample else {
                line.set_attribute("hidden", "")?;
                tip.set_attribute("hidden", "")?;
                continue;
            };
            let point = sample.point;
            let x = sample.x * 100.;
            line.remove_attribute("hidden")?;
            line.set_attribute("style", &format!("left:{x:.2}%"))?;
            tip.remove_attribute("hidden")?;
            let (up, down) = if chart.has_attribute("data-reverse") {
                (point.down, point.up)
            } else {
                (point.up, point.down)
            };
            let side = if x > 60. { "left" } else { "right" };
            tip.set_attribute("style", &format!("{side}:6px"))?;
            let end = board.series(&key).map_or(point.at, |s| s.last().at);
            let clock = |at| draw::sample_time(num(board.live(), "time"), end - at);
            let time = if sample.first == point.at {
                clock(point.at)
            } else {
                format!("{}–{}", clock(sample.first), clock(point.at))
            };
            if key.starts_with("temp:") {
                tip.set_text_content(Some(&format!("{time}   {down:.1} °C")));
            } else {
                tip.set_inner_html(&format!(
                    r#"{time}<span class="dk-flow"><span class="dk-up">↑ {}</span><span class="dk-down">↓ {}</span></span>"#,
                    draw::bitrate(up), draw::bitrate(down)
                ));
            }
        }
        Ok(())
    }

    fn wheel(&self, event: &WheelEvent) -> Result<(), JsValue> {
        let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return Ok(());
        };
        if let (Some(map), Some(camera)) = (target.closest("[data-map=free]")?, self.camera.get()) {
            event.prevent_default();
            let frame = map.get_bounding_client_rect();
            let at = (
                f64::from(event.client_x()) - frame.left(),
                f64::from(event.client_y()) - frame.top(),
            );
            self.camera
                .set(Some(camera.zoom(at, (-event.delta_y() * 0.0016).exp())));
            self.aim();
        }
        Ok(())
    }
}

fn requested(window: &Window) -> String {
    window
        .location()
        .search()
        .and_then(|s| UrlSearchParams::new_with_str(&s))
        .ok()
        .and_then(|p| p.get("view"))
        .map(|v| if v == "peers" { "topology".into() } else { v })
        .filter(|v| !family(v).is_empty())
        .unwrap_or_else(|| "home".into())
}

fn viewport_height(window: &Window) -> f64 {
    window
        .inner_height()
        .ok()
        .and_then(|h| h.as_f64())
        .unwrap_or(900.)
}

pub fn attach(
    window: &Window,
    doc: &Document,
    root: &Element,
    refresh: Element,
    poll: Rc<Poll>,
) -> Result<(), JsValue> {
    let zh = doc
        .document_element()
        .and_then(|e| e.get_attribute("lang"))
        .is_some_and(|lang| lang.starts_with("zh"));
    let mobile = window.match_media("(max-width: 767px)")?;
    let narrow = move || mobile.as_ref().is_some_and(|media| media.matches());
    let app = Rc::new(App {
        window: window.clone(),
        doc: doc.clone(),
        root: root.clone(),
        zh,
        probes: root.has_attribute("data-latency"),
        events: root.has_attribute("data-events"),
        poll: poll.clone(),
        board: RefCell::default(),
        ui: RefCell::new(Ui {
            narrow: narrow(),
            viewport_height: viewport_height(window),
            bandwidth: doc
                .query_selector(&format!(r#"#search-pages a[href="{}"]"#, home::BANDWIDTH))?
                .is_some(),
            ..Ui::default()
        }),
        full_at: Cell::new(now()),
        probed_at: Cell::default(),
        logged_at: Cell::default(),
        model: OnceCell::new(),
        water: RefCell::default(),
        plot: RefCell::default(),
        camera: Cell::default(),
        pan: Cell::default(),
        hover: RefCell::default(),
    });
    if let Some(data) = doc
        .get_element_by_id("deck-state")
        .and_then(|n| n.text_content())
        .and_then(|s| json::parse(&s).ok())
    {
        app.ingest(data);
    }
    app.open(&requested(window))?;
    app.extra();

    let on = app.clone();
    listen(doc, "click", move |e| {
        let _ = on.click(&e);
    })?;
    for name in ["input", "change"] {
        let on = app.clone();
        listen(root, name, move |e| {
            let _ = on.input(&e);
        })?;
    }
    for name in [
        "pointerdown",
        "pointermove",
        "pointerleave",
        "pointercancel",
        "pointerup",
    ] {
        let on = app.clone();
        listen(root, name, move |e| {
            if let Some(e) = e.dyn_ref::<PointerEvent>() {
                let _ = on.pointer(e);
            }
        })?;
    }
    let on = app.clone();
    listen(root, "wheel", move |e| {
        if let Some(e) = e.dyn_ref::<WheelEvent>() {
            let _ = on.wheel(e);
        }
    })?;
    let on = app.clone();
    listen(window, "resize", move |_| {
        // Crossing the mobile breakpoint changes markup, even when polls are paused.
        let small = narrow();
        let changed = {
            let mut ui = on.ui.borrow_mut();
            ui.viewport_height = viewport_height(&on.window);
            std::mem::replace(&mut ui.narrow, small) != small
        };
        if changed || on.ui.borrow().view == "topology" {
            on.camera.set(None);
            let _ = on.render();
        } else {
            let _ = on.draw_rates();
        }
    })?;
    let on = app.clone();
    listen(window, "popstate", move |_| {
        let _ = on.open(&requested(&on.window));
        on.extra();
    })?;
    let on = app.clone();
    status::install(window, refresh, poll, LIVE, move || on.tick())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_world_is_centred_and_zooms_around_the_pointer() {
        let camera = Camera::fit((1000., 400.), (1040., 640.));
        assert_eq!((camera.x, camera.y, camera.k), (20., 120., 1.));
        let near = camera.zoom((520., 320.), 2.);
        assert!(camera.auto_fit && !near.auto_fit);
        // The world point under (520, 320) was (500, 200).
        assert_eq!(
            (near.x + 500. * near.k, near.y + 200. * near.k),
            (520., 320.)
        );
        assert_eq!(camera.zoom((0., 0.), 1000.).k, 2.5);
        assert_eq!(Camera::fit((1000., 9000.), (1040., 640.)).y, 12.);
    }

    #[test]
    fn every_view_has_a_place_in_the_navigation() {
        for view in [
            "home", "hardware", "radio", "clients", "topology", "timeline",
        ] {
            assert!(family(view).contains(&view));
        }
        assert!(family("unknown").is_empty());
    }
}
