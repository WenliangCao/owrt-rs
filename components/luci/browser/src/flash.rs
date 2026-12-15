//! The server owns paths, access, image checks and one-use review tickets.
//! File bytes stay in a browser Blob until transport. They never enter Wasm.
use crate::{changes, listen, notice, post, reboot, request, tabs};
use js_sys::{Array, JSON, Reflect, encode_uri_component};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    Blob, Document, Element, File, HtmlElement, HtmlFormElement, HtmlInputElement,
    HtmlSelectElement, HtmlTextAreaElement, ProgressEvent, Window,
};

const PATH: &str = "/cgi-bin/luci/admin/system/flash";

fn child(element: &Element, selector: &str) -> Result<Element, JsValue> {
    element.query_selector(selector)?.ok_or(JsValue::NULL)
}
fn field(value: &JsValue, key: &str) -> Result<String, JsValue> {
    Reflect::get(value, &key.into())?
        .as_string()
        .ok_or(JsValue::NULL)
}
fn disabled(button: &Element, value: bool) -> Result<(), JsValue> {
    if value {
        button.set_attribute("disabled", "")
    } else {
        button.remove_attribute("disabled")
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Archive,
    Image,
}
impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Archive => "backup",
            Self::Image => "image",
        }
    }
    fn prefix(self) -> char {
        match self {
            Self::Archive => 'B',
            Self::Image => 'F',
        }
    }
}

#[derive(Clone)]
enum Phase {
    Idle,
    Picking(Kind),
    Listing,
    Reviewing(Kind, String),
    Busy,
    Waiting,
}

struct Editor {
    view: Element,
    panel: Element,
    phase: RefCell<Phase>,
}

impl Editor {
    fn label(&self, key: &str) -> String {
        self.view
            .get_attribute(&format!("data-{key}"))
            .unwrap_or_default()
    }
    // Hold the initiating button until the chooser hands off to a
    // review, not until the entire review or reboot has finished.
    fn start(&self, action: &str) -> Result<(), JsValue> {
        let button = child(&self.view, &format!("button[data-action={action}]"))?;
        button.set_attribute("data-pending", &button.text_content().unwrap_or_default())?;
        button.class_list().add_1("spinning")?;
        disabled(&button, true)?;
        button.unchecked_ref::<HtmlElement>().blur()
    }
    fn finish(&self) -> Result<(), JsValue> {
        if let Some(button) = self.view.query_selector("button[data-pending]")? {
            button.set_text_content(button.get_attribute("data-pending").as_deref());
            button.remove_attribute("data-pending")?;
            button.class_list().remove_1("spinning")?;
            disabled(&button, false)?;
        }
        Ok(())
    }
    fn layer(&self) -> Result<Element, JsValue> {
        changes::overlay(&self.view.owner_document().ok_or(JsValue::NULL)?)
    }
    fn show(&self, html: &str, phase: Phase) -> Result<(), JsValue> {
        let layer = self.layer()?;
        layer.set_attribute("data-busy", "")?;
        self.panel
            .set_class_name(if matches!(phase, Phase::Listing) {
                "modal cbi-modal"
            } else {
                "modal"
            });
        self.panel.set_inner_html(html);
        self.phase.replace(phase);
        layer.append_child(&self.panel)?;
        changes::present(&layer, "[data-flash-panel]")
    }
    fn template(&self, name: &str, phase: Phase) -> Result<(), JsValue> {
        self.show(
            &child(&self.view, &format!("template[data-content={name}]"))?.inner_html(),
            phase,
        )
    }
    fn dismiss(&self) -> Result<(), JsValue> {
        self.finish()?;
        self.phase.replace(Phase::Idle);
        if let Some(layer) = self.panel.parent_element() {
            layer.remove_attribute("data-busy")?;
            self.panel.remove();
            self.panel.set_text_content(None);
            changes::close(&layer)?;
        }
        Ok(())
    }
    fn alert(&self, message: &str) -> Result<(), JsValue> {
        self.dismiss()?;
        notice::show(&self.view, message, notice::Kind::Danger)
    }

    fn response(&self, want: &str, code: u16, body: &str) -> Result<(), JsValue> {
        self.finish()?;
        if code == 403 {
            return self.alert(&self.label("denied"));
        }
        if code != 200 {
            return Err(JsValue::NULL);
        }
        let result = JSON::parse(body)?;
        let get = |k: &str| field(&result, k);
        let state = get("state")?;
        if state == "error" {
            let mut m = get("message")?;
            if let Ok(d) = get("detail")
                && !d.is_empty()
            {
                m.push('\n');
                m.push_str(&d);
            }
            return self.alert(&m);
        }
        if state != want {
            return Err(JsValue::NULL);
        }
        match want {
            "saved" => {
                self.view
                    .set_attribute("data-revision", &get("revision")?)?;
                self.dismiss()?;
                notice::show(&self.view, &self.label("saved"), notice::Kind::Info)
            }
            "cancel" => self.dismiss(),
            "list" => self.show(&get("html")?, Phase::Listing),
            "image" | "backup" => {
                let kind = if want == "image" {
                    Kind::Image
                } else {
                    Kind::Archive
                };
                self.show(&get("html")?, Phase::Reviewing(kind, get("ticket")?))
            }
            "reset" | "restore" | "flash" => {
                self.template(want, Phase::Waiting)?;
                reboot::reconnect(&self.view, &self.panel)
            }
            _ => Err(JsValue::NULL),
        }
    }
    fn callback(self: &Rc<Self>, want: &'static str) -> impl FnOnce(u16, String) + use<> {
        let editor = self.clone();
        move |code, body| {
            if editor.response(want, code, &body).is_err() {
                let message = editor.label("failure");
                let message = if want == "saved" {
                    editor.label("bad-save").replace("%s", &message)
                } else {
                    message
                };
                let _ = editor.alert(&message);
                // Do not submit again after losing the final reply.
                if matches!(want, "reset" | "restore" | "flash") && !matches!(code, 400 | 403 | 404)
                {
                    editor.phase.replace(Phase::Waiting);
                }
            }
        }
    }
    fn send(self: &Rc<Self>, command: &Array, want: &'static str) -> Result<(), JsValue> {
        let value = String::from(encode_uri_component(&String::from(JSON::stringify(
            command,
        )?)));
        let body = format!("token={}&command={value}", self.label("token"));
        self.phase.replace(Phase::Busy);
        post(PATH, &body, 65_000, self.callback(want))
    }
    fn download(&self, command: &Array) -> Result<(), JsValue> {
        let doc = self.view.owner_document().ok_or(JsValue::NULL)?;
        let form = doc.create_element("form")?.dyn_into::<HtmlFormElement>()?;
        form.set_method("post");
        form.set_action(PATH);
        for (k, v) in [
            ("token", self.label("token")),
            ("command", String::from(JSON::stringify(command)?)),
        ] {
            let input = doc
                .create_element("input")?
                .dyn_into::<HtmlInputElement>()?;
            input.set_type("hidden");
            input.set_name(k);
            input.set_value(&v);
            form.append_child(&input)?;
        }
        self.view.append_child(&form)?;
        let result = form.submit();
        form.remove();
        result
    }
    fn file(&self) -> Result<File, JsValue> {
        child(&self.panel, "input[type=file]")?
            .dyn_into::<HtmlInputElement>()?
            .files()
            .and_then(|files| files.item(0))
            .ok_or(JsValue::NULL)
    }
    fn select(&self) -> Result<(), JsValue> {
        let button = child(&self.panel, "[data-action=upload]")?;
        let Ok(file) = self.file() else {
            return disabled(&button, true);
        };
        let name = file.name();
        let display = name.rsplit(['/', '\\']).next().unwrap_or_default();
        let size = crate::amount::bytes(file.size() as i64);
        let body = child(&self.panel, "p")?;
        let doc = body.owner_document().ok_or(JsValue::NULL)?;
        let items = doc.create_element("ul")?;
        for (key, value) in [("name-label", display), ("size-label", &size)] {
            let item = doc.create_element("li")?;
            item.set_text_content(Some(&format!("{}: {value}", self.label(key))));
            items.append_child(&item)?;
        }
        body.set_text_content(None);
        body.append_child(&items)?;
        disabled(&button, false)?;
        button.unchecked_ref::<HtmlElement>().focus()
    }

    fn upload(self: &Rc<Self>, kind: Kind) -> Result<(), JsValue> {
        let file = self.file()?;
        let prefix = format!("{}{}", kind.prefix(), self.label("token"));
        let payload = Blob::new_with_blob_sequence(&Array::of2(&prefix.into(), file.as_ref()))?;
        self.template("upload", Phase::Busy)?;
        let bar = child(&self.panel, ".cbi-progressbar")?;
        let fill = child(&bar, "div")?;
        request(PATH, 0, self.callback(kind.name()), |xhr| {
            xhr.set_request_header("Content-Type", "application/octet-stream")?;
            let upload = xhr.upload()?;
            let button = child(&self.view, "button[data-pending]")?;
            let label = button.clone();
            listen(&upload, "progress", move |event| {
                if let Some(p) = event.dyn_ref::<ProgressEvent>()
                    && p.length_computable()
                    && p.total() > 0.
                {
                    let amount = format!("{:.2}%", 100. * p.loaded() / p.total());
                    if matches!(kind, Kind::Image) && label.has_attribute("data-pending") {
                        label.set_text_content(Some(&amount));
                    }
                    let _ = bar.set_attribute("title", &amount);
                    let _ = fill.set_attribute("style", &format!("width:{amount}"));
                }
            })?;
            let editor = self.clone();
            listen(&upload, "load", move |_| {
                if matches!(*editor.phase.borrow(), Phase::Busy)
                    && button.has_attribute("data-pending")
                {
                    match kind {
                        Kind::Image => {
                            button.set_text_content(Some(&editor.label("check-image")));
                            let _ = editor.template("verify", Phase::Busy);
                        }
                        Kind::Archive => button.set_text_content(Some(&editor.label("checking"))),
                    }
                }
            })?;
            xhr.send_with_opt_blob(Some(&payload))
        })
    }
    fn option(&self, name: &str) -> Option<HtmlInputElement> {
        child(&self.panel, &format!("input[name={name}]"))
            .ok()?
            .dyn_into()
            .ok()
    }
    fn change(&self, target: &HtmlInputElement) -> Result<(), JsValue> {
        match (&*self.phase.borrow(), target.name().as_str()) {
            (Phase::Picking(_), _) => self.select(),
            (Phase::Reviewing(Kind::Image, _), "keep") => {
                for name in ["skip", "pkgs"] {
                    if let Some(box_) = self.option(name) {
                        box_.set_disabled(!target.checked());
                    }
                }
                Ok(())
            }
            (Phase::Reviewing(Kind::Image, _), "force") => disabled(
                &child(&self.panel, "[data-action=continue]")?,
                !target.checked(),
            ),
            _ => Ok(()),
        }
    }
    fn action(self: &Rc<Self>, action: &str) -> Result<(), JsValue> {
        let state = self.phase.borrow().clone();
        if matches!(state, Phase::Idle)
            && matches!(action, "restore" | "sysupgrade" | "save" | "showlist")
        {
            self.start(action)?;
        }
        match (state, action) {
            (Phase::Idle, "dl_backup") => self.download(&Array::of1(&"backup".into())),
            (Phase::Idle, "mtddownload") => {
                let id = child(&self.view, "select")?
                    .dyn_into::<HtmlSelectElement>()?
                    .value();
                self.download(&Array::of2(&"block".into(), &id.into()))
            }
            (Phase::Idle, "save") => {
                let text = child(&self.view, "textarea")?
                    .dyn_into::<HtmlTextAreaElement>()?
                    .value();
                self.send(
                    &Array::of3(&"save".into(), &self.label("revision").into(), &text.into()),
                    "saved",
                )
            }
            (Phase::Idle, "showlist") => self.send(&Array::of1(&"list".into()), "list"),
            (Phase::Idle, "reset") => {
                let window = web_sys::window().ok_or(JsValue::NULL)?;
                if !window.confirm_with_message(&self.label("question"))? {
                    return Ok(());
                }
                self.template("reset", Phase::Busy)?;
                self.send(&Array::of1(&"reset".into()), "reset")
            }
            (Phase::Idle, "restore" | "sysupgrade") => {
                let kind = if action == "restore" {
                    Kind::Archive
                } else {
                    Kind::Image
                };
                self.template("pick", Phase::Picking(kind))
            }
            (Phase::Picking(_), "browse") => {
                child(&self.panel, "input[type=file]")?
                    .dyn_into::<HtmlInputElement>()?
                    .click();
                Ok(())
            }
            (Phase::Picking(kind), "upload") => self.upload(kind),
            (Phase::Listing, "dismiss") => self.dismiss(),
            (Phase::Picking(_), "dismiss") => {
                self.dismiss()?;
                notice::show(&self.view, &self.label("aborted"), notice::Kind::Plain)
            }
            (Phase::Reviewing(kind, ticket), "cancel") => self.send(
                &Array::of3(&"cancel".into(), &kind.name().into(), &ticket.into()),
                "cancel",
            ),
            (Phase::Reviewing(Kind::Archive, ticket), "continue") => {
                self.send(&Array::of2(&"restore".into(), &ticket.into()), "restore")
            }
            (Phase::Reviewing(Kind::Image, ticket), "continue") => {
                let cmd = Array::of2(&"flash".into(), &ticket.into());
                for name in ["keep", "force", "skip", "pkgs"] {
                    let on = self
                        .option(name)
                        .is_some_and(|input| !input.disabled() && input.checked());
                    cmd.push(&on.into());
                }
                self.template("flash", Phase::Busy)?;
                self.send(&cmd, "flash")
            }
            _ => Ok(()),
        }
    }
}

pub(super) fn activate(window: &Window, doc: &Document) -> Result<(), JsValue> {
    let Some(view) = doc.query_selector("[data-flash]")? else {
        return Ok(());
    };
    tabs::attach(window, view.clone())?;
    if view
        .query_selector("template[data-content=pick]")?
        .is_none()
    {
        return Ok(());
    }
    notice::attach(&doc.get_element_by_id("maincontent").ok_or(JsValue::NULL)?)?;
    let panel = doc.create_element("div")?;
    panel.set_attribute("role", "dialog")?;
    panel.set_attribute("aria-modal", "true")?;
    panel.set_attribute("data-flash-panel", "")?;
    let editor = Rc::new(Editor {
        view: view.clone(),
        panel: panel.clone(),
        phase: RefCell::new(Phase::Idle),
    });
    for area in [&view, &panel] {
        let e = editor.clone();
        listen(area, "click", move |event| {
            let Some(button) = event
                .target()
                .and_then(|el| el.dyn_into::<Element>().ok())
                .and_then(|el| el.closest("button[data-action]").ok().flatten())
            else {
                return;
            };
            if button.has_attribute("disabled") {
                return;
            }
            event.prevent_default();
            if let Some(action) = button.get_attribute("data-action")
                && e.action(&action).is_err()
            {
                let _ = e.alert(&e.label("failure"));
            }
        })?;
    }
    listen(&panel, "change", move |event| {
        if let Some(input) = event
            .target()
            .and_then(|el| el.dyn_into::<HtmlInputElement>().ok())
        {
            let _ = editor.change(&input);
        }
    })
}
