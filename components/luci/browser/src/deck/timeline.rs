//! The router's day, read back from its log: who joined and left, when a
//! device changed band, when the uplink dropped. Choosing a moment rebuilds
//! who was on Wi-Fi then, by undoing every later join and leave.

use super::kind::Kind;
use super::state::{Band, Client, list, text};
use super::view::{Scene, empty};
use crate::html::escape;
use crate::json::Json;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Join,
    Leave,
    Move,
    Interface(bool),
    Link(bool),
    Login(bool),
    Boot,
}

impl What {
    fn group(self) -> &'static str {
        match self {
            Self::Join | Self::Leave => "devices",
            Self::Move => "moves",
            Self::Interface(_) | Self::Link(_) => "links",
            Self::Login(_) | Self::Boot => "system",
        }
    }
    fn class(self) -> &'static str {
        match self {
            Self::Join | Self::Interface(true) | Self::Link(true) => "good",
            Self::Leave | Self::Boot => "",
            Self::Move | Self::Login(true) => "info",
            Self::Interface(false) | Self::Link(false) | Self::Login(false) => "weak",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub at: String,
    pub what: What,
    /// Hardware address, interface, port or user.
    pub who: String,
    /// Radio, or the address of a sign-in.
    pub place: String,
    /// The radio left behind by a move.
    pub from: String,
    /// Seconds online, for a leave.
    pub stayed: Option<i64>,
    pub times: u32,
}

/// Router-local Unix seconds of a `YYYY-MM-DD hh:mm:ss` stamp.
pub(super) fn seconds(at: &str) -> Option<i64> {
    let part = |range: std::ops::Range<usize>| at.get(range)?.parse::<i64>().ok();
    let (y, m, d) = (part(0..4)?, part(5..7)?, part(8..10)?);
    // Days from civil, with March as the first month.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d;
    Some((days - 719469) * 86400 + part(11..13)? * 3600 + part(14..16)? * 60 + part(17..19)?)
}

/// A change of radio is logged as a join and a leave, in either order, within
/// moments. Shown apart they would read as two visits.
const TOGETHER: i64 = 6;

pub fn read(log: &Json) -> Vec<Event> {
    let mut out: Vec<Event> = Vec::new();
    // Index of each device's last station event.
    let mut last: BTreeMap<String, usize> = BTreeMap::new();
    let gap = |a: &str, b: &str| seconds(b).zip(seconds(a)).map_or(i64::MAX, |(b, a)| b - a);
    for row in list(log, "events") {
        let Some(row) = row.as_array() else { continue };
        let cell = |n: usize| row.get(n).and_then(Json::as_str).unwrap_or_default();
        let on = row.get(4) == Some(&Json::Bool(true));
        let (at, kind, who, place) = (cell(0), cell(1), cell(2), cell(3));
        let mut event = Event {
            at: at.to_owned(),
            what: What::Boot,
            who: who.to_owned(),
            place: place.to_owned(),
            from: String::new(),
            stayed: None,
            times: 1,
        };
        match kind {
            "station" => {
                let previous = last.get(who).copied();
                if let Some(index) = previous
                    && gap(&out[index].at, at) <= TOGETHER
                {
                    let known = &mut out[index];
                    match (known.what, on) {
                        // Left one radio, then joined another (or the same).
                        (What::Leave, true) => {
                            known.what = What::Move;
                            known.from = std::mem::replace(&mut known.place, place.to_owned());
                            continue;
                        }
                        // Joined the new radio before the old one let go.
                        (What::Join | What::Move, false) if known.place != place => {
                            known.what = What::Move;
                            known.from = place.to_owned();
                            continue;
                        }
                        _ => {}
                    }
                }
                event.what = if on { What::Join } else { What::Leave };
                last.insert(who.to_owned(), out.len());
            }
            "interface" => event.what = What::Interface(on),
            "link" => event.what = What::Link(on),
            "login" => {
                event.what = What::Login(on);
                // Repeated sign-ins of one tool are one line with a count.
                if let Some(same) = out
                    .iter_mut()
                    .rev()
                    .find(|e| matches!(e.what, What::Login(_)))
                    && (same.what, same.who.as_str(), same.place.as_str())
                        == (event.what, who, place)
                    && gap(&same.at, at) < 1800
                {
                    same.at = event.at;
                    same.times += 1;
                    continue;
                }
            }
            "boot" => last.clear(),
            _ => continue,
        }
        out.push(event);
    }
    // Visits are measured last: a leave which became a move did not end one.
    out.sort_by(|a, b| a.at.cmp(&b.at));
    let mut open: BTreeMap<&str, i64> = BTreeMap::new();
    let mut stays = Vec::new();
    for (index, event) in out.iter().enumerate() {
        let Some(now) = seconds(&event.at) else {
            continue;
        };
        match event.what {
            What::Join => {
                open.entry(&event.who).or_insert(now);
            }
            What::Leave => {
                if let Some(start) = open.remove(event.who.as_str()) {
                    stays.push((index, now - start));
                }
            }
            What::Boot => open.clear(),
            _ => {}
        }
    }
    for (index, stay) in stays {
        out[index].stayed = Some(stay);
    }
    out
}

/// Who was on Wi-Fi at a moment: today's stations with later events undone.
pub fn present(events: &[Event], now: &[Client], moment: &str) -> BTreeMap<String, String> {
    let mut on: BTreeMap<String, String> = now
        .iter()
        .filter(|c| c.online() && c.wireless())
        .map(|c| (c.mac.clone(), c.via.clone()))
        .collect();
    for event in events.iter().rev().take_while(|e| e.at.as_str() > moment) {
        match event.what {
            What::Join => {
                on.remove(&event.who);
            }
            What::Leave => {
                on.insert(event.who.clone(), event.place.clone());
            }
            What::Move => {
                on.insert(event.who.clone(), event.from.clone());
            }
            _ => {}
        }
    }
    on
}

struct Names<'a> {
    clients: &'a [Client],
    log: &'a Json,
}

impl Names<'_> {
    fn client(&self, mac: &str) -> Option<&Client> {
        self.clients.iter().find(|c| c.mac == mac)
    }
    /// The current name, else the one it had when the log saw it.
    fn name(&self, mac: &str) -> String {
        if let Some(client) = self.client(mac).filter(|c| !c.name.is_empty()) {
            return client.name.clone();
        }
        self.logged(mac, 1).unwrap_or_else(|| mac.to_owned())
    }
    fn logged(&self, mac: &str, cell: usize) -> Option<String> {
        self.log
            .get("names")?
            .get(mac)?
            .as_array()?
            .get(cell)?
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }
    fn address(&self, mac: &str) -> String {
        self.client(mac)
            .map(|c| c.ip.clone())
            .filter(|ip| !ip.is_empty())
            .or_else(|| self.logged(mac, 0))
            .unwrap_or_default()
    }
    fn kind(&self, mac: &str) -> Kind {
        match self.client(mac) {
            Some(client) if client.kind != Kind::Unknown => client.kind,
            _ => Kind::guess(&self.name(mac), false),
        }
    }
}

fn glyph(what: What) -> &'static str {
    match what {
        What::Join => "M1.5 6.5q6.5-6 13 0M4 9q4-3.7 8 0M8 12.5h.1",
        What::Leave => "M8 2v5.5M4.5 4a5.7 5.7 0 1 0 7 0",
        What::Move => "M2 5.5h11l-3-3M14 10.5H3l3 3",
        What::Interface(_) => {
            "M1.5 8a6.5 6.5 0 1 0 13 0 6.5 6.5 0 1 0-13 0M1.5 8h13M8 1.5c-4 3-4 10 0 13 4-3 4-10 0-13"
        }
        What::Link(_) => "M3 13V4h10v9zM6 4v3h4V4M6 13v-2h4v2",
        What::Login(_) => "M4 8a3 3 0 1 1 6 0 3 3 0 0 1-6 0M10 8h5m-1 0v2.5",
        What::Boot => "M13.5 8a5.5 5.5 0 1 1-1.6-3.9M13.5 1.5v3h-3",
    }
}

fn mark(what: What) -> String {
    format!(
        r#"<svg class="dk-mark" viewBox="0 0 16 16" aria-hidden="true"><path d="{}"/></svg>"#,
        glyph(what)
    )
}

fn word(scene: &Scene<'_>, what: What) -> &'static str {
    let (en, zh) = match what {
        What::Join => ("joined", "上线"),
        What::Leave => ("left", "离线"),
        What::Move => ("moved", "切换"),
        What::Interface(true) => ("connected", "已连接"),
        What::Interface(false) => ("disconnected", "已断开"),
        What::Link(true) => ("plugged in", "插线"),
        What::Link(false) => ("unplugged", "拔线"),
        What::Login(true) => ("signed in", "登录"),
        What::Login(false) => ("sign-in refused", "登录失败"),
        What::Boot => ("router started", "路由器启动"),
    };
    if scene.zh { zh } else { en }
}

fn weekday(scene: &Scene<'_>, day: &str) -> String {
    let index = seconds(&format!("{day} 00:00:00")).map_or(0, |s| s / 86400);
    // 1970-01-01 was a Thursday.
    let zh = ["四", "五", "六", "日", "一", "二", "三"];
    let en = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    let n = index.rem_euclid(7) as usize;
    if scene.zh {
        format!("周{}", zh[n])
    } else {
        en[n].to_owned()
    }
}

fn short_day(day: &str) -> &str {
    day.get(5..).unwrap_or(day)
}

pub fn render(scene: &Scene<'_>) -> String {
    let Some(log) = &scene.board.history else {
        return format!(
            r#"<div class="dk dk-timeline">{}</div>"#,
            empty(if scene.events {
                scene.t("Reading the router's log…", "正在读取路由器日志…")
            } else {
                scene.t(
                    "This account may not read the system log.",
                    "当前账号没有读取系统日志的权限。",
                )
            })
        );
    };
    let ui = scene.ui;
    let events = read(log);
    let names = Names {
        clients: scene.clients,
        log,
    };
    let radios = scene.board.radios();
    let place = |dev: &str| {
        radios
            .iter()
            .find(|r| r.dev == dev)
            .map_or(escape(dev), |r| scene.radio_name(r))
    };
    let band = |dev: &str| {
        radios
            .iter()
            .find(|r| r.dev == dev)
            .map_or(escape(dev), |r| r.band.name().to_owned())
    };
    let days: BTreeSet<&str> = events.iter().filter_map(|e| e.at.get(..10)).collect();
    let day = days
        .get(ui.day.as_str())
        .or_else(|| days.last())
        .copied()
        .unwrap_or_default();
    let of_device = |e: &&Event| ui.device.is_empty() || e.who == ui.device;
    let of_kind = |e: &&Event| ui.events == "all" || e.what.group() == ui.events;
    let mut out = String::from(
        r#"<div class="dk dk-timeline"><aside class="dk-side"><div class="dk-filters">"#,
    );
    for (key, en, zh) in [
        ("all", "Everything", "全部事件"),
        ("devices", "Joins and leaves", "设备上下线"),
        ("moves", "Band changes", "切换频段"),
        ("links", "Internet and ports", "宽带与网口"),
        ("system", "Sign-ins and restarts", "登录与重启"),
    ] {
        let count = events
            .iter()
            .filter(of_device)
            .filter(|e| key == "all" || e.what.group() == key)
            .count();
        let _ = write!(
            out,
            r#"<button type="button" data-act="events:{key}" aria-pressed="{}"><span>{}</span><b>{count}</b></button>"#,
            ui.events == key,
            scene.t(en, zh)
        );
    }
    let _ = write!(
        out,
        r#"</div><h3 class="dk-cap">{}</h3><div class="dk-filters dk-devices"><button type="button" data-act="device:" aria-pressed="{}"><span>{}</span></button>"#,
        scene.t("Device", "设备"),
        ui.device.is_empty(),
        scene.t("All devices", "全部设备")
    );
    let mut devices: BTreeMap<&str, usize> = BTreeMap::new();
    for event in &events {
        if matches!(event.what, What::Join | What::Leave | What::Move) {
            *devices.entry(&event.who).or_default() += 1;
        }
    }
    let mut devices: Vec<_> = devices.into_iter().collect();
    devices.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    for (mac, count) in &devices {
        let online = names.client(mac).is_some_and(Client::online);
        let _ = write!(
            out,
            r#"<button type="button" data-key="{mac}" data-act="device:{mac}" aria-pressed="{}">{}<span>{}<i class="dk-dot {}"></i></span><b>{count}</b></button>"#,
            ui.device == *mac,
            names.kind(mac).art(),
            escape(&names.name(mac)),
            if online { "good" } else { "" },
            mac = escape(mac),
        );
    }
    let since = text(log, "since");
    let _ = write!(
        out,
        r#"</div><p class="dk-hint">{} {}</p></aside>"#,
        scene.t("The log reaches back to", "日志最早到"),
        escape(since.get(..16).unwrap_or(since))
    );

    let today: Vec<_> = events
        .iter()
        .filter(|e| e.at.starts_with(day))
        .filter(of_device)
        .filter(of_kind)
        .collect();
    let choices: Vec<_> = days
        .iter()
        .rev()
        .take(7)
        .map(|d| (*d, format!("{} <i>{}</i>", short_day(d), weekday(scene, d))))
        .collect();
    let _ = write!(
        out,
        r#"<div class="dk-ruler"><div class="dk-days">{}</div><div class="dk-hours">"#,
        scene.choice("day", day, &choices)
    );
    let moment = if ui.moment.starts_with(day) && !day.is_empty() {
        ui.moment.as_str()
    } else {
        ""
    };
    for hour in (0..24).rev() {
        let stamp = format!("{day} {hour:02}");
        let inside: Vec<_> = today.iter().filter(|e| e.at.starts_with(&stamp)).collect();
        let mut chips = String::new();
        for group in ["devices", "moves", "links", "system"] {
            let these: Vec<_> = inside.iter().filter(|e| e.what.group() == group).collect();
            if let Some(first) = these.last() {
                let _ = write!(
                    chips,
                    r#"<i class="dk-chip-event {}">{}{}</i>"#,
                    first.what.class(),
                    mark(first.what),
                    if these.len() > 1 {
                        these.len().to_string()
                    } else {
                        String::new()
                    }
                );
            }
        }
        let _ = write!(
            out,
            r#"<button type="button" class="dk-hour{}" data-act="moment:{stamp}:59:59" aria-pressed="{}"><span>{hour:02}:00</span><em></em>{chips}</button>"#,
            if inside.is_empty() { " quiet" } else { "" },
            !moment.is_empty() && moment.starts_with(&stamp),
        );
    }
    out.push_str("</div></div>");

    // A chosen hour narrows the list to what happened within it.
    let hour = moment.get(..13).unwrap_or_default();
    let shown: Vec<_> = today.iter().filter(|e| e.at.starts_with(hour)).collect();
    let _ = write!(
        out,
        r#"<div class="dk-events"><div class="dk-hd"><h3>{} {}{}<small>{} {}</small></h3></div>"#,
        short_day(day),
        weekday(scene, day),
        hour.get(11..)
            .map_or(String::new(), |h| format!(" {h}:00–{h}:59")),
        shown.len(),
        scene.t("events", "条")
    );
    if !moment.is_empty() {
        let on = present(&events, scene.clients, moment);
        let clock = moment.get(11..16).unwrap_or_default();
        let _ = write!(
            out,
            r#"<section class="dk-then"><h4>{} {clock} · <b>{}</b><button type="button" data-act="moment:">{}</button></h4><div>"#,
            scene.t("On Wi-Fi at", "无线在线终端"),
            on.len(),
            scene.t("Clear", "清除")
        );
        for (mac, dev) in &on {
            let band = radios
                .iter()
                .find(|r| r.dev == *dev)
                .map_or(Band::Unknown, |r| r.band);
            let _ = write!(
                out,
                r#"<span>{}<b>{}</b><small>{}</small></span>"#,
                names.kind(mac).art(),
                escape(&names.name(mac)),
                band.name()
            );
        }
        out.push_str("</div></section>");
    }
    out.push_str(r#"<div class="dk-table dk-log">"#);
    for (index, event) in shown.iter().rev().enumerate() {
        let device = matches!(event.what, What::Join | What::Leave | What::Move);
        let (art, who, note, address) = if device {
            (
                names.kind(&event.who).art(),
                escape(&names.name(&event.who)),
                if event.what == What::Move && event.from != event.place {
                    format!("{} → {}", band(&event.from), band(&event.place))
                } else {
                    place(&event.place)
                },
                escape(&names.address(&event.who)),
            )
        } else {
            let who = match event.what {
                What::Boot => scene.t("Router", "路由器").to_owned(),
                What::Interface(_) | What::Link(_) => escape(&event.who.to_uppercase()),
                _ => escape(&event.who),
            };
            (
                format!(
                    r#"<i class="dk-round {}">{}</i>"#,
                    event.what.class(),
                    mark(event.what)
                ),
                who,
                if event.times > 1 {
                    format!("× {}", event.times)
                } else {
                    String::new()
                },
                escape(&event.place),
            )
        };
        let word = if event.what == What::Move && event.from == event.place {
            scene.t("reconnected", "重连")
        } else {
            word(scene, event.what)
        };
        let _ = write!(
            out,
            r#"<div class="dk-row" data-key="{}-{index}"><time>{}</time><span class="dk-who">{art}<b>{who}</b></span><span class="dk-q {}">{}{word}</span><span>{note}</span><span class="dk-dim">{}</span><span class="dk-ip">{address}</span></div>"#,
            escape(&event.at),
            escape(event.at.get(11..16).unwrap_or_default()),
            event.what.class(),
            mark(event.what),
            event.stayed.map_or(String::new(), |s| format!(
                "{} {}",
                scene.t("online for", "在线"),
                scene.duration(s as f64)
            )),
        );
    }
    if shown.is_empty() {
        out.push_str(&empty(scene.t("Nothing happened", "没有相关事件")));
    }
    out.push_str("</div></div></div>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn log(rows: &str) -> Json {
        parse(&format!(r#"{{"since":"2026-12-26 22:06:59","events":[{rows}],"names":{{"02:00:00:00:00:09":["192.0.2.9","Pixel"]}}}}"#)).unwrap()
    }

    const PHONE: &str = "02:00:00:00:00:01";

    fn station(at: &str, dev: &str, on: bool) -> String {
        format!(r#"["2026-12-29 {at}","station","{PHONE}","{dev}",{on}]"#)
    }

    #[test]
    fn a_change_of_radio_is_one_event_in_either_order() {
        let rows = [
            station("10:00:00", "a", true),
            station("11:00:00", "a", false),
            station("11:00:01", "b", true),
            station("12:00:00", "a", true),
            station("12:00:02", "b", false),
            station("13:00:00", "a", false),
        ]
        .join(",");
        let events = read(&log(&rows));
        let view: Vec<_> = events
            .iter()
            .map(|e| (e.what, e.from.as_str(), e.place.as_str(), e.stayed))
            .collect();
        assert_eq!(
            view,
            [
                (What::Join, "", "a", None),
                (What::Move, "a", "b", None),
                (What::Move, "b", "a", None),
                (What::Leave, "", "a", Some(10_800)),
            ]
        );
    }

    #[test]
    fn a_moment_is_rebuilt_by_undoing_what_came_later() {
        let rows = [
            station("10:00:00", "a", true),
            station("11:00:00", "a", false),
            station("11:00:01", "b", true),
            station("13:00:00", "b", false),
        ]
        .join(",");
        let events = read(&log(&rows));
        let at = |clock: &str| {
            present(&events, &[], &format!("2026-12-29 {clock}"))
                .into_values()
                .collect::<Vec<_>>()
        };
        assert!(at("09:59:59").is_empty());
        assert_eq!(at("10:30:00"), ["a"]);
        assert_eq!(at("12:00:00"), ["b"]);
        assert!(at("13:00:01").is_empty());
    }

    #[test]
    fn repeated_sign_ins_are_counted_and_a_refusal_stays_separate() {
        let login =
            |at: &str, ok: bool| format!(r#"["2026-12-29 {at}","login","root","192.0.2.5",{ok}]"#);
        let rows = [
            login("10:00:00", true),
            login("10:05:00", true),
            login("10:06:00", false),
            login("12:00:00", true),
        ]
        .join(",");
        let events = read(&log(&rows));
        let view: Vec<_> = events.iter().map(|e| (e.what, e.times)).collect();
        assert_eq!(
            view,
            [
                (What::Login(true), 2),
                (What::Login(false), 1),
                (What::Login(true), 1)
            ]
        );
    }

    #[test]
    fn stamps_order_across_month_and_leap_day() {
        let day = |s: &str| seconds(&format!("{s} 00:00:00")).unwrap() / 86400;
        assert_eq!(day("2026-01-01") - day("2025-12-31"), 1);
        assert_eq!(day("2028-03-01") - day("2028-02-28"), 2);
        assert_eq!(day("2026-03-01") - day("2026-02-28"), 1);
        assert!(seconds("bad").is_none());
    }

    #[test]
    fn the_page_names_devices_which_have_left_for_good() {
        let mut board = super::super::state::tests::board();
        board.history = Some(log(
            r#"["2026-12-29 08:00:00","station","02:00:00:00:00:09","phy1-ap0",true]"#,
        ));
        let clients = board.clients();
        let ui = super::super::view::Ui::default();
        let html = render(&Scene {
            board: &board,
            clients: &clients,
            ui: &ui,
            zh: true,
            events: true,
            probes: true,
        });
        assert!(html.contains("Pixel") && html.contains("周二"));
        assert!(html.contains("home (5G)"));
    }
}
