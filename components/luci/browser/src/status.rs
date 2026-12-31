//! Shared refresh and pause controls.

use crate::{changes, listen};
use js_sys::{Array, Function, Object, Reflect};
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, HtmlElement, Window};

pub(super) fn formatter(node: &Element) -> Result<Function, JsValue> {
    let options = Object::new();
    for (key, value) in [
        ("dateStyle", "medium".into()),
        (
            "timeStyle",
            node.get_attribute("data-style")
                .unwrap_or_else(|| "long".into()),
        ),
        (
            "timeZone",
            node.get_attribute("data-zone")
                .unwrap_or_else(|| "UTC".into()),
        ),
        (
            "hourCycle",
            node.get_attribute("data-hour").unwrap_or_default(),
        ),
    ] {
        if !value.is_empty() {
            Reflect::set(&options, &key.into(), &value.into())?;
        }
    }
    // A configured but unknown timezone can throw RangeError. Reflect gives
    // this panel a fallible constructor without aborting every other handler.
    let intl = Reflect::get(&js_sys::global(), &"Intl".into())?;
    let ctor: Function = Reflect::get(&intl, &"DateTimeFormat".into())?.dyn_into()?;
    let format = Reflect::construct(&ctor, &Array::of2(&JsValue::UNDEFINED, &options))?;
    Reflect::get(&format, &"format".into())?.dyn_into()
}

/// An in-flight response loses ownership of the view as soon as the
/// user pauses. Resuming before it arrives must not resurrect stale data
/// or allow a second request to overlap the first.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Ready,
    Waiting,
    Paused,
    PausedWaiting,
    PausedManual,
    Draining,
}

#[derive(Default)]
pub(super) struct Poll {
    phase: Cell<Phase>,
    editing: Cell<bool>,
}

impl Poll {
    pub(super) fn paused(&self) -> bool {
        matches!(
            self.phase.get(),
            Phase::Paused | Phase::PausedWaiting | Phase::PausedManual
        )
    }

    #[cfg(test)]
    fn ready(&self) -> bool {
        self.phase.get() == Phase::Ready && !self.editing.get()
    }

    // A response captured before a user edit cannot re-enable its button.
    fn begin_edit(&self) -> bool {
        if self.editing.replace(true) {
            return false;
        }
        if self.phase.get() == Phase::Waiting {
            self.phase.set(Phase::Draining);
        }
        true
    }

    // Explicit filters remain usable while automatic refreshing is paused.
    pub(super) fn request(&self, manual: bool) -> bool {
        if self.editing.get() {
            return false;
        }
        match self.phase.get() {
            Phase::Ready => self.sent(),
            Phase::Paused if manual => self.phase.set(Phase::PausedManual),
            _ => return false,
        }
        true
    }
    fn sent(&self) {
        self.phase.set(Phase::Waiting);
    }

    fn toggle(&self) -> bool {
        use Phase::*;
        let next = match self.phase.get() {
            Ready => Paused,
            Waiting | Draining => PausedWaiting,
            Paused => Ready,
            PausedWaiting => Draining,
            PausedManual => Waiting,
        };
        self.phase.set(next);
        matches!(next, Paused | PausedWaiting)
    }

    // A multi-step reader must not start the next RPC after pause.
    pub(super) fn receiving(&self) -> bool {
        self.phase.get() == Phase::Waiting
    }

    pub(super) fn finish(&self) -> bool {
        use Phase::*;
        let before = self.phase.get();
        self.phase.set(match before {
            PausedWaiting | Paused | PausedManual => Paused,
            Ready | Waiting | Draining => Ready,
        });
        matches!(before, Waiting | PausedManual)
    }
}

pub(super) fn applying(view: &Element) -> bool {
    view.owner_document()
        .and_then(|d| d.get_element_by_id("modal_overlay"))
        .is_some_and(|e| e.has_attribute("data-busy"))
}

pub(super) fn activate(window: &Window, doc: &Document) -> Result<(), JsValue> {
    let Some(refresh) = doc.get_element_by_id("refresh") else {
        return Ok(());
    };
    let Some(view) = doc.get_element_by_id("view") else {
        return Ok(());
    };
    let state = Rc::new(Poll::default());
    if view.has_attribute("data-deck") {
        editing(doc, state.clone())?;
        return crate::deck::attach(window, doc, &view, refresh, state);
    }
    if view.has_attribute("data-system") {
        return crate::system::attach(window, &view, refresh, state);
    }
    if view.has_attribute("data-dhcp") {
        return crate::system::dhcp::attach(window, &view, refresh, state);
    }
    if view.has_attribute("data-wireless") {
        return crate::system::wireless::attach(window, &view, refresh, state);
    }
    if view.has_attribute("data-interfaces") {
        return crate::system::interfaces::attach(window, &view, refresh, state);
    }
    if view.has_attribute("data-switches") {
        return crate::system::switch::attach(window, &view, refresh, state);
    }
    if view.has_attribute("data-channel") {
        return crate::channel::attach(window, &view, refresh, state);
    }
    if view.has_attribute("data-legacy") {
        let mut tick = crate::firewall::legacy::attach(window, &view, state.clone())?;
        if view.query_selector("[data-missing-iptables]")?.is_some()
            && view
                .query_selector(r#"div[data-tab="ip6tables"]"#)?
                .is_none()
        {
            return refresh.set_attribute("hidden", "");
        }
        tick();
        return install(window, refresh, state, 5000, tick);
    }
    if view.has_attribute("data-graph") {
        let mut tick = crate::graph::attach(doc, &view, state.clone())?;
        if refresh.has_attribute("hidden") {
            return Ok(());
        }
        if !doc.hidden() {
            tick();
        }
        return install(window, refresh, state, 3000, tick);
    }
    if let Some(log) = doc.get_element_by_id("content_syslog") {
        let tick = crate::logs::attach(doc, log, state.clone())?;
        return install(window, refresh, state, 5000, tick);
    }
    Ok(())
}

fn editing(doc: &Document, editor: Rc<Poll>) -> Result<(), JsValue> {
    listen(doc, "click", move |ev| {
        let Some(target) = ev.target().and_then(|node| node.dyn_into::<Element>().ok()) else {
            return;
        };
        if let Ok(Some(button)) = target.closest("[data-reserve],[data-upgrades],[data-radio]")
            && !button.has_attribute("disabled")
            && editor.begin_edit()
        {
            let done = editor.clone();
            if changes::edit_status(&button, move || done.editing.set(false)).is_err() {
                editor.editing.set(false);
            }
        }
    })
}
pub(super) fn install(
    window: &Window,
    refresh: Element,
    state: Rc<Poll>,
    interval: i32,
    mut tick: impl FnMut() + 'static,
) -> Result<(), JsValue> {
    schedule(window, refresh, state, interval, move |_| tick()).map(drop)
}

fn should_poll(requested: bool, hidden: bool, pause_when_hidden: bool) -> bool {
    requested && !(pause_when_hidden && hidden)
}

/// Keep the indicator, the interval and the in-flight reply policy together.
/// Channel analysis pauses itself after a band's first result.
pub(super) struct Clock {
    window: Window,
    document: Document,
    refresh: Element,
    notice: Option<Element>,
    state: Rc<Poll>,
    requested: Cell<bool>,
    interval: i32,
    timer: Cell<Option<i32>>,
    tick: Function,
}
impl Clock {
    fn start(&self) -> Result<(), JsValue> {
        let handle = self
            .window
            .set_interval_with_callback_and_timeout_and_arguments_0(&self.tick, self.interval)?;
        self.timer.set(Some(handle));
        Ok(())
    }
    pub(super) fn active(&self) -> bool {
        self.timer.get().is_some()
    }
    fn sync_timer(&self) -> Result<(), JsValue> {
        let active = should_poll(
            self.requested.get(),
            self.document.hidden(),
            self.notice.is_some(),
        );
        if self.active() == active {
            return Ok(());
        }
        if active {
            self.start()?;
        } else if let Some(handle) = self.timer.take() {
            self.window.clear_interval_with_handle(handle);
        }
        self.state.toggle();
        if active {
            self.tick.call0(&JsValue::UNDEFINED)?;
        }
        Ok(())
    }

    pub(super) fn set_active(&self, active: bool) -> Result<(), JsValue> {
        self.requested.set(active);
        self.sync_timer()?;
        let label = self
            .refresh
            .get_attribute(if active { "data-on" } else { "data-off" });
        self.refresh.set_text_content(label.as_deref());
        if let Some(label) = label {
            self.refresh.set_attribute("aria-label", &label)?;
            self.refresh.set_attribute("title", &label)?;
        }
        self.refresh
            .set_attribute("data-style", if active { "active" } else { "inactive" })?;
        if let Some(notice) = &self.notice {
            if active {
                notice.set_attribute("hidden", "")?;
            } else {
                notice.remove_attribute("hidden")?;
            }
        }
        Ok(())
    }
}

pub(super) fn schedule(
    window: &Window,
    refresh: Element,
    state: Rc<Poll>,
    interval: i32,
    mut tick: impl FnMut(Rc<Clock>) + 'static,
) -> Result<Rc<Clock>, JsValue> {
    let document = window.document().ok_or(JsValue::NULL)?;
    let notice = document.get_element_by_id("pause-notice");
    // An interval must not retain itself after it is cleared.
    let clock = Rc::new_cyclic(|owner: &std::rc::Weak<Clock>| {
        let handle = owner.clone();
        let callback = Closure::<dyn FnMut()>::new(move || {
            if let Some(clock) = handle.upgrade() {
                tick(clock)
            }
        });
        Clock {
            window: window.clone(),
            document: document.clone(),
            refresh: refresh.clone(),
            notice: notice.clone(),
            state,
            requested: Cell::new(true),
            interval,
            timer: Cell::new(None),
            tick: callback.into_js_value().unchecked_into(),
        }
    });
    if should_poll(true, document.hidden(), notice.is_some()) {
        clock.start()?;
    } else {
        clock.state.toggle();
    }
    let control = clock.clone();
    listen(&refresh, "click", move |_| {
        let _ = control.set_active(!control.requested.get());
    })?;
    if let Some(notice) = notice {
        let visibility = clock.clone();
        listen(&document, "visibilitychange", move |_| {
            let _ = visibility.sync_timer();
        })?;
        if let Some(button) = notice.query_selector("button")? {
            let control = clock.clone();
            listen(&button, "click", move |_| {
                if control.set_active(true).is_ok()
                    && let Some(refresh) = control.refresh.dyn_ref::<HtmlElement>()
                {
                    let _ = refresh.focus();
                }
            })?;
        }
    }
    Ok(clock)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_filter_during_pause_does_not_resume_timer() {
        let poll = Poll::default();
        assert!(poll.toggle());
        assert!(!poll.request(false));
        assert!(poll.request(true));
        assert!(!poll.request(true));
        assert!(poll.finish());
        assert!(!poll.ready());
        assert!(!poll.toggle());
        assert!(poll.ready());
    }

    #[test]
    fn visibility_pauses_automatically_without_overriding_manual_pause() {
        assert!(should_poll(true, false, true));
        assert!(!should_poll(true, true, true));
        assert!(!should_poll(false, false, true));
        assert!(!should_poll(false, true, true));
        assert!(should_poll(true, true, false)); // Reconnection and non-overview pages.
        assert!(!should_poll(false, true, false));
    }
    #[test]
    fn reservation_drops_preceding_snapshot_without_resuming_paused_view() {
        let state = Poll::default();
        state.sent();
        assert!(state.begin_edit());
        assert!(!state.begin_edit());
        assert!(!state.finish());
        assert!(!state.ready());
        assert!(state.toggle());
        state.editing.set(false);
        assert!(!state.ready());
        assert!(!state.toggle());
        assert!(state.ready());
    }

    #[test]
    fn pause_and_immediate_resume_must_not_publish_the_old_response() {
        let poll = Poll::default();
        poll.sent();
        assert!(poll.toggle());
        assert!(!poll.toggle());
        assert!(!poll.ready());
        assert!(!poll.finish());
        assert!(poll.ready());
        poll.sent();
        assert!(poll.finish());
        assert!(!poll.finish());
    }

    #[test]
    fn every_pause_during_an_outstanding_request_invalidates_it() {
        for n in 0..=17 {
            let poll = Poll::default();
            poll.sent();
            for click in 0..n {
                assert!(!poll.ready());
                assert_eq!(poll.toggle(), click % 2 == 0);
            }
            assert!(!poll.ready());
            assert_eq!(poll.finish(), n == 0);
            assert_eq!(poll.ready(), n % 2 == 0);
            if n % 2 == 1 {
                assert!(!poll.toggle());
                assert!(poll.ready());
            }
        }
    }
}
