//! Polling owns exactly one outstanding request. Response replacement is
//! confined to #view; menu, indicators and local collapse state survive.

mod chassis;
mod peers;
mod traffic;

const OVERVIEW_INTERVAL: i32 = 5000;

use crate::{changes, listen, sort};
use js_sys::{Array, Date, Function, Object, Reflect};
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, DomParser, Element, Event, HtmlElement, Storage, SupportedType, Window,
    XmlHttpRequest,
};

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

fn clock(node: &Element) -> Result<(), JsValue> {
    let Some(seconds) = node
        .get_attribute("data-clock")
        .and_then(|s| s.parse::<f64>().ok())
    else {
        return Ok(());
    };
    let render = formatter(node)?;
    let date = Date::new(&(seconds * 1000.0).into());
    let text = render.call1(&JsValue::UNDEFINED, &date)?.as_string();
    node.set_text_content(text.as_deref());
    Ok(())
}

// A folded header may be expanded while a poll which omitted its
// content is still on the wire. A missing body is not a fresh snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Folded,
    Collecting,
    Current,
}

impl Section {
    fn resolve(folded_now: bool, missing: bool) -> Self {
        match (folded_now, missing) {
            (true, _) => Self::Folded,
            (false, true) => Self::Collecting,
            (false, false) => Self::Current,
        }
    }
}

fn show(section: &Element, state: Section) -> Result<(), JsValue> {
    let hidden = match state {
        Section::Current => return Ok(()),
        Section::Folded => true,
        Section::Collecting => false,
    };
    let Some(button) = section.query_selector("[data-hide]")? else {
        return Ok(());
    };
    let text = button.get_attribute(if hidden { "data-show" } else { "data-hide" });
    button.set_text_content(text.as_deref());
    button.set_class_name(if hidden { "label notice" } else { "label" });
    button.set_attribute("data-style", if hidden { "active" } else { "inactive" })?;
    if let Some(content) = section
        .last_element_child()
        .and_then(|e| e.dyn_into::<HtmlElement>().ok())
    {
        content
            .style()
            .set_property("display", if hidden { "none" } else { "block" })?;
        if !hidden {
            // Reopening an include is not a fresh snapshot. Do not leave
            // the old station actions available while waiting for a poll.
            let text = section
                .closest("[data-overview]")?
                .and_then(|root| root.get_attribute("data-collecting"));
            content.set_inner_html(r#"<p><em class="spinning"></em></p>"#);
            if let Some(spinner) = content.query_selector("em")? {
                spinner.set_text_content(text.as_deref());
            }
        }
    }
    Ok(())
}

fn refresh_dom(view: &Element, hidden: impl Fn(&str) -> bool) -> Result<(), JsValue> {
    if let Some(time) = view.query_selector("[data-clock]")? {
        let _ = clock(&time);
    }
    sort::restore(view)?;
    let sections = view.query_selector_all("[data-section]")?;
    for i in 0..sections.length() {
        if let Some(section) = sections.item(i).and_then(|n| n.dyn_into::<Element>().ok())
            && let Some(key) = section.get_attribute("data-section")
        {
            let skipped = section.has_attribute("data-panel")
                && section
                    .last_element_child()
                    .is_some_and(|body| !body.has_child_nodes());
            show(&section, Section::resolve(hidden(&key), skipped))?;
        }
    }
    Ok(())
}

fn toggle(event: &Event, store: Option<&Storage>) -> Result<(), JsValue> {
    let Some(button) = event
        .target()
        .and_then(|target| target.dyn_into::<Element>().ok())
    else {
        return Ok(());
    };
    if let Some(th) = button.closest("th[data-sortable-row]")? {
        return sort::clicked(&th);
    }
    if !button.has_attribute("data-hide") {
        return Ok(());
    }
    let Some(section) = button.closest("[data-section]")? else {
        return Ok(());
    };
    let hidden = button.get_attribute("data-style").as_deref() != Some("active");
    // A click alone never brings new data.
    show(&section, Section::resolve(hidden, true))?;
    if let Some(key) = section.get_attribute("data-section")
        && let Some(store) = store
    {
        let _ = if hidden {
            store.set_item(&key, "hide")
        } else {
            store.remove_item(&key)
        };
    }
    Ok(())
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

fn overview_url(dsl_hidden: bool, wifi_hidden: bool) -> &'static str {
    match (dsl_hidden, wifi_hidden) {
        (false, false) => "/cgi-bin/luci/admin/status/overview?poll=1",
        (true, false) => "/cgi-bin/luci/admin/status/overview?poll=1&skip=dsl",
        (false, true) => "/cgi-bin/luci/admin/status/overview?poll=1&skip=wifi",
        (true, true) => "/cgi-bin/luci/admin/status/overview?poll=1&skip=both",
    }
}

// Read the live headers when the response arrives, not a captured copy
// or a potentially unavailable Storage implementation. A fold made in
// flight must survive replacement and is not a reason to lose other rows.
fn install_overview(target: &Element, incoming: &Element) -> Result<(), JsValue> {
    let mut hidden = Vec::new();
    let folded = target.query_selector_all("[data-hide][data-style=active]")?;
    for i in 0..folded.length() {
        if let Some(button) = folded
            .item(i)
            .and_then(|node| node.dyn_into::<Element>().ok())
            && let Some(section) = button.closest("[data-section]")?
            && let Some(title) = section.get_attribute("data-section")
        {
            hidden.push(title);
        }
    }
    refresh_dom(incoming, |key| hidden.iter().any(|title| title == key))?;
    // Upstream fades sections in once, on first render. A refresh that
    // inserts new section nodes would replay the theme's fade-in on every
    // poll and blink the whole page.
    let fading = incoming.query_selector_all(".fade-in")?;
    for i in 0..fading.length() {
        if let Some(node) = fading.item(i).and_then(|n| n.dyn_into::<Element>().ok()) {
            node.class_list().remove_1("fade-in")?;
        }
    }
    let focus = target
        .query_selector("[data-ax]:focus,[data-ax] button:focus")?
        .map(|el| el.get_attribute("data-pose").unwrap_or_default());
    chassis::refresh(target, incoming)?;
    target.replace_children_with_node(&Array::from(&incoming.child_nodes()));
    chassis::restore(target, focus);
    Ok(())
}

fn poll(state: &Rc<Poll>, view: &Element, traffic: &traffic::Traffic) -> Result<(), JsValue> {
    if !state.ready() || applying(view) {
        return Ok(());
    }
    let req = XmlHttpRequest::new()?;
    let url = if view.has_attribute("data-network-map") {
        "/cgi-bin/luci/admin/status/overview?poll=1&view=peers"
    } else {
        overview_url(
            view.query_selector("[data-panel=dsl] [data-hide][data-style=active]")?
                .is_some(),
            view.query_selector("[data-panel=wifi] [data-hide][data-style=active]")?
                .is_some(),
        )
    };
    req.open("GET", url)?;
    req.set_timeout(10_000);
    let xhr = req.clone();
    let task = state.clone();
    let target = view.clone();
    let traffic = traffic.clone();
    let end = Closure::<dyn FnMut(Event)>::once(move |_| {
        if !task.finish() || applying(&target) {
            return;
        }
        if xhr.status() == Ok(403)
            && let Some(w) = web_sys::window()
        {
            let _ = w.location().reload();
            return;
        }
        if xhr.status() == Ok(200)
            && let Ok(Some(body)) = xhr.response_text()
            && let Ok(parser) = DomParser::new()
            && let Ok(doc) = parser.parse_from_string(&body, SupportedType::TextHtml)
            && let Some(incoming) = doc.get_element_by_id("view")
            && incoming.has_attribute("data-overview")
            && incoming.has_attribute("data-network-map")
                == target.has_attribute("data-network-map")
        {
            let focus = traffic::focus(&target);
            if target
                .query_selector(".hl-scope[open]")
                .ok()
                .flatten()
                .is_some()
                && let Ok(Some(details)) = incoming.query_selector(".hl-scope")
            {
                let _ = details.set_attribute("open", "");
            }
            traffic.observe(&incoming);
            if install_overview(&target, &incoming).is_ok() {
                if target.has_attribute("data-network-map") {
                    let _ = peers::refresh(&target);
                } else {
                    let _ = traffic.draw(&target, focus);
                }
            }
        }
    });
    req.set_onloadend(Some(end.as_ref().unchecked_ref()));
    req.send()?;
    state.sent();
    let _ = end.into_js_value();
    Ok(())
}

pub(super) fn activate(window: &Window, doc: &Document) -> Result<(), JsValue> {
    let Some(refresh) = doc.get_element_by_id("refresh") else {
        return Ok(());
    };
    let Some(view) = doc.get_element_by_id("view") else {
        return Ok(());
    };
    let state = Rc::new(Poll::default());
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
    // Only an overview may poll and replace its entire body. A refresh
    // indicator on another page must never discard an edit in progress.
    if !view.has_attribute("data-overview") {
        return Ok(());
    }
    if view.has_attribute("data-network-map") {
        peers::activate(window, &view)?;
    } else if view.query_selector("[data-ax]")?.is_some() {
        let _ = chassis::activate(&view);
    }
    let traffic = traffic::Traffic::activate(&view)?;
    let store = window.local_storage().ok().flatten();
    refresh_dom(&view, |key| {
        store
            .as_ref()
            .and_then(|s| s.get_item(key).ok().flatten())
            .as_deref()
            == Some("hide")
    })?;
    let editor = state.clone();
    // The upgrade include lives outside #view so polling cannot
    // recreate a dismissed prompt or repeat a network request.
    listen(doc, "click", move |ev| {
        let Some(target) = ev.target().and_then(|node| node.dyn_into::<Element>().ok()) else {
            return;
        };
        if let Some(open) = target
            .owner_document()
            .and_then(|d| d.query_selector("[data-radio][open]").ok().flatten())
            && !open.contains(Some(&target))
        {
            let _ = changes::fold(&open);
        }
        if let Ok(Some(button)) = target.closest("[data-reserve],[data-upgrades],[data-radio]")
            && (!button.has_attribute("data-addlist")
                || matches!(
                    changes::choose(&button, &target),
                    Ok(changes::Choice::Run(_))
                ))
            && !button.has_attribute("disabled")
            && editor.begin_edit()
        {
            let done = editor.clone();
            if changes::edit_status(&button, move || done.editing.set(false)).is_err() {
                editor.editing.set(false);
            }
            return;
        }
        let _ = toggle(&ev, store.as_ref());
    })?;
    let timer = state.clone();
    let timer_traffic = traffic.clone();
    install(window, refresh, state, OVERVIEW_INTERVAL, move || {
        let _ = poll(&timer, &view, &timer_traffic);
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
    fn reopen_between_request_and_reply_never_shows_a_skipped_snapshot() {
        for (dsl, wifi, suffix) in [
            (false, false, ""),
            (false, true, "&skip=wifi"),
            (true, false, "&skip=dsl"),
            (true, true, "&skip=both"),
        ] {
            let path = "/cgi-bin/luci/admin/status/overview?poll=1";
            assert_eq!(overview_url(dsl, wifi), format!("{path}{suffix}"));
            for skipped in [dsl, wifi] {
                assert_eq!(Section::resolve(true, skipped), Section::Folded);
                let open = Section::resolve(false, skipped);
                if skipped {
                    assert_eq!(open, Section::Collecting);
                } else {
                    assert_eq!(open, Section::Current);
                }
            }
        }
    }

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
