//! One asynchronous request per view. Controls are never replaced while the
//! operator is typing. Log messages only reach text nodes and textarea.value.

mod filter;
mod timeline;
use crate::{
    listen, post,
    status::{self, Poll},
};
use filter::{Kernel, System, Text};
use js_sys::{Array, Date, JSON, Reflect};
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Ring,
    File,
    Kernel,
}

impl Source {
    fn path(self) -> &'static str {
        match self {
            Self::Kernel => "/cgi-bin/luci/admin/status/logs/dmesg",
            Self::Ring | Self::File => "/cgi-bin/luci/admin/status/logs/syslog",
        }
    }
}

struct Reader {
    doc: Document,
    root: Element,
    area: Element,
    source: Source,
    token: String,
    poll: Rc<Poll>,
    changed: Cell<bool>,
    queued: Cell<bool>,
    reset_page: Cell<bool>,
    page: Cell<usize>,
    page_size: usize,
}

fn element(doc: &Document, id: &str) -> Result<Element, JsValue> {
    doc.get_element_by_id(id).ok_or(JsValue::NULL)
}

impl Reader {
    fn value(&self, id: &str) -> String {
        self.doc
            .get_element_by_id(id)
            .and_then(|e| Reflect::get(&e, &"value".into()).ok())
            .and_then(|v| v.as_string())
            .unwrap_or_default()
    }

    fn checked(&self, id: &str) -> bool {
        self.doc
            .get_element_by_id(id)
            .and_then(|e| Reflect::get(&e, &"checked".into()).ok())
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    fn text(&self) -> Text {
        Text {
            needle: self.value("logTextFilter"),
            inverted: self.checked("invertLogTextSearch"),
        }
    }

    fn kernel(&self) -> Kernel {
        Kernel {
            start: if self.changed.get() {
                self.value("logFromTime").parse().ok()
            } else {
                Some(0.)
            },
            end: self.value("logToTime").parse().ok(),
            invert_time: self.checked("invertLogRangeTime"),
            level: self.value("logSeveritySelect").parse().unwrap_or(0),
            invert_level: self.checked("invertSeverity"),
            descending: self.checked("invertAscendingSort"),
            text: self.text(),
        }
    }

    fn system(&self) -> System {
        let facility = self.value("logFacilitySelect");
        let level = self.value("logSeveritySelect");
        System {
            facility: Text {
                needle: if facility == "any" {
                    String::new()
                } else {
                    format!("{facility}.")
                },
                inverted: self.checked("invertLogFacilitySearch"),
            },
            severity: Text {
                needle: if level == "any" {
                    String::new()
                } else {
                    format!(".{level}")
                },
                inverted: self.checked("invertLogSeveritySearch"),
            },
            text: self.text(),
        }
    }

    fn ring(&self, raw: &str) -> Result<Vec<String>, JsValue> {
        let entries = JSON::parse(raw)?.dyn_into::<Array>()?;
        let render = status::formatter(&self.root)?;
        let filter = self.system();
        let mut lines = Vec::new();
        for row in entries.iter() {
            let entry = row.dyn_into::<Array>()?;
            let date = Date::new(&entry.get(0));
            let time = render
                .call1(&JsValue::UNDEFINED, &date)?
                .as_string()
                .ok_or(JsValue::NULL)?;
            let msg = entry.get(1).as_string().ok_or(JsValue::NULL)?;
            let line = format!("[{time}] {msg}");
            if filter.accepts(&line) {
                lines.push(line);
            }
        }
        Ok(lines)
    }

    fn display(&self, lines: &[impl AsRef<str>]) -> Result<(), JsValue> {
        let mut text = String::new();
        for (i, line) in lines.iter().enumerate() {
            if i != 0 {
                text.push('\n');
            }
            text.push_str(line.as_ref());
        }
        let reset = self.reset_page.replace(false);
        if reset {
            self.page.set(0);
        }
        let error = self.doc.get_element_by_id("log-error");
        if let Some(loading) = self.doc.get_element_by_id("log-loading") {
            // Equivalent to LuCI's first view insertion. Do not expose a
            // half-built form or an empty one-line log during the first read.
            self.area.set_text_content(Some(&text));
            loading.remove();
            element(&self.doc, "view")?.remove_attribute("style")?;
        } else if self.value("syslog") != text {
            Reflect::set(&self.area, &"value".into(), &JsValue::from_str(&text))?;
        } else if !reset && error.is_none() {
            return Ok(());
        }
        self.area
            .set_attribute("rows", &(lines.len() + 1).to_string())?;
        if let Some(note) = error {
            note.remove();
        }
        self.timeline(&text)
    }

    fn apply(&self, source: Source, body: &str) -> Result<(), JsValue> {
        match source {
            Source::Kernel => self.display(&self.kernel().lines(body)),
            Source::Ring => self.display(&self.ring(body)?),
            Source::File => {
                let filter = self.system();
                self.display(
                    &body
                        .trim()
                        .split('\n')
                        .filter(|line| filter.accepts(line))
                        .collect::<Vec<_>>(),
                )
            }
        }
    }

    fn failure(&self, code: u16) -> Result<(), JsValue> {
        self.display(&[] as &[&str])?;
        let note = self.doc.create_element("div")?;
        note.set_id("log-error");
        note.set_class_name("alert-message error");
        note.set_attribute("role", "alert")?;
        let mut message = self.root.get_attribute("data-failure").unwrap_or_default();
        if code >= 400 {
            message.push_str(&format!(" (HTTP {code})"));
        }
        note.set_text_content(Some(&message));
        self.root.prepend_with_node_1(&note)
    }

    fn fetch(self: &Rc<Self>, source: Source) -> Result<(), JsValue> {
        let query = match source {
            Source::Kernel => "source=kernel".to_owned(),
            Source::File => "source=file".to_owned(),
            Source::Ring => {
                let lines = if self.changed.get() {
                    filter::row_limit(&self.value("logMaxRows"))
                } else {
                    Some(1000)
                };
                lines.map_or_else(
                    || "source=ring".to_owned(),
                    |n| format!("source=ring&lines={n}"),
                )
            }
        };
        let reader = self.clone();
        post(
            source.path(),
            &format!("token={}&{query}", self.token),
            10000,
            move |code, body| {
                let _ = reader.receive(source, code, &body);
            },
        )
    }

    fn receive(self: &Rc<Self>, source: Source, code: u16, body: &str) -> Result<(), JsValue> {
        let active = self.poll.finish() && !status::applying(&self.root);
        if self.queued.replace(false) {
            self.read(true);
            return Ok(());
        }
        if !active {
            return Ok(());
        }
        if code == 200 && self.apply(source, body).is_ok() {
            return Ok(());
        }
        if source == Source::Ring && self.poll.request(true) {
            if self.fetch(Source::File).is_ok() {
                return Ok(());
            }
            self.poll.finish();
        }
        self.failure(code)
    }

    fn read(self: &Rc<Self>, manual: bool) {
        if status::applying(&self.root) {
            return;
        }
        if !self.poll.request(manual) {
            if manual {
                self.queued.set(true);
            }
            return;
        }
        if self.fetch(self.source).is_err() {
            self.poll.finish();
            let _ = self.failure(0);
        }
    }
}

pub(super) fn attach(
    doc: &Document,
    root: Element,
    poll: Rc<Poll>,
) -> Result<impl FnMut() + use<>, JsValue> {
    let source = match root.get_attribute("data-source").as_deref() {
        Some("kernel") => Source::Kernel,
        Some("ring") => Source::Ring,
        _ => return Err(JsValue::NULL),
    };
    let reader = Rc::new(Reader {
        doc: doc.clone(),
        area: element(doc, "syslog")?,
        source,
        token: root.get_attribute("data-token").ok_or(JsValue::NULL)?,
        root: root.clone(),
        poll,
        changed: Cell::default(),
        queued: Cell::default(),
        reset_page: Cell::default(),
        page: Cell::default(),
        // The desktop timeline uses a 43 CSS pixel row.
        page_size: (doc.document_element().ok_or(JsValue::NULL)?.client_height() / 43).max(1)
            as usize,
    });
    for event in ["change", "input"] {
        let editor = reader.clone();
        listen(&root, event, move |ev| {
            if let Some(item) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) {
                let id = item.id();
                let immediate =
                    matches!(id.as_str(), "logFromTime" | "logToTime" | "logTextFilter");
                if id != "syslog" && (event == "input") == immediate {
                    editor.changed.set(true);
                    editor.reset_page.set(true);
                    editor.read(true);
                }
            }
        })?;
    }
    timeline::attach(&reader)?;
    if !doc.hidden() {
        reader.read(false);
    }
    Ok(move || reader.read(false))
}
