//! What the open view needs to draw itself, and the words shared by views.

use super::draw;
use super::state::{Band, Board, Client, Presence, Radio};
use crate::html::escape;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Total,
    Rate,
    Name,
    Address,
    Signal,
}

/// Choices made on the page. They survive a refresh and a change of view.
pub struct Ui {
    pub view: String,
    /// A phone's width.
    pub narrow: bool,
    /// The session's menu includes the per-interface bandwidth page.
    pub bandwidth: bool,
    pub port: String,
    pub sensor: String,
    pub filter: String,
    pub query: String,
    pub sort: Sort,
    pub open: String,
    pub band: Band,
    pub scanning: bool,
    pub map_query: String,
    pub map_filters: bool,
    pub scope: Option<Band>,
    pub show_online: bool,
    pub show_offline: bool,
    pub active_only: bool,
    pub by_kind: bool,
    pub folded: BTreeSet<String>,
    pub unfolded: BTreeSet<String>,
    pub day: String,
    pub events: String,
    pub device: String,
    pub moment: String,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            view: "home".into(),
            narrow: false,
            bandwidth: false,
            port: String::new(),
            sensor: String::new(),
            filter: "online".into(),
            query: String::new(),
            sort: Sort::Total,
            open: String::new(),
            band: Band::Five,
            scanning: false,
            map_query: String::new(),
            map_filters: false,
            scope: None,
            show_online: true,
            show_offline: false,
            active_only: false,
            by_kind: false,
            folded: BTreeSet::new(),
            unfolded: BTreeSet::new(),
            day: String::new(),
            events: "all".into(),
            device: String::new(),
            moment: String::new(),
        }
    }
}

pub struct Scene<'a> {
    pub board: &'a Board,
    pub clients: &'a [Client],
    pub ui: &'a Ui,
    pub zh: bool,
    /// Whether the router can be asked for the log and for round trips.
    pub events: bool,
    pub probes: bool,
}

pub const NONE: &str = "—";

pub fn or_none(value: Option<String>) -> String {
    value.unwrap_or_else(|| NONE.into())
}

impl Scene<'_> {
    pub fn t<'t>(&self, en: &'t str, zh: &'t str) -> &'t str {
        if self.zh { zh } else { en }
    }

    pub fn online(&self) -> impl Iterator<Item = &Client> {
        self.clients.iter().filter(|c| c.online())
    }

    pub fn duration(&self, seconds: f64) -> String {
        let seconds = seconds.max(0.) as u64;
        let (d, h, m) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
        let (day, hour, minute, second) = if self.zh {
            ("天", "小时", "分", "秒")
        } else {
            ("d", "h", "m", "s")
        };
        if d > 0 {
            format!("{d} {day} {h} {hour}")
        } else if h > 0 {
            format!("{h} {hour} {m} {minute}")
        } else if m > 0 {
            format!("{m} {minute}")
        } else {
            format!("{seconds} {second}")
        }
    }

    pub fn name(&self, client: &Client) -> String {
        escape(client.title(self.t("Unnamed device", "未命名设备")))
    }

    pub fn kind(&self, client: &Client) -> &'static str {
        let (en, zh) = client.kind.label();
        if self.zh { zh } else { en }
    }

    /// Port `lan2` is printed `LAN2` on the case.
    pub fn via(&self, client: &Client) -> (String, String) {
        if client.presence == Presence::Offline {
            return (NONE.into(), String::new());
        }
        if client.band == Band::Wired {
            return if client.via.is_empty() {
                (
                    self.t("Unknown link", "未知接入方式").into(),
                    self.t("DHCP lease only", "只有 DHCP 租约").into(),
                )
            } else {
                (
                    format!(
                        "{} {}",
                        self.t("Port", "网口"),
                        escape(&client.via.to_uppercase())
                    ),
                    client
                        .link
                        .map_or(String::new(), |(rate, _)| speed(rate / 1000.)),
                )
            };
        }
        (
            format!("Wi-Fi {}", client.band.name()),
            escape(&client.ssid),
        )
    }

    pub fn signal(&self, client: &Client) -> String {
        match client.signal {
            Some(value) => format!(
                r#"<span class="dk-q {}">{}{value} dBm</span>"#,
                draw::Quality::of(value).class(),
                draw::signal(value)
            ),
            None if client.band == Band::Wired && !client.via.is_empty() => {
                format!(r#"<span class="dk-dim">{}</span>"#, self.t("Wired", "有线"))
            }
            None => format!(r#"<span class="dk-dim">{NONE}</span>"#),
        }
    }

    pub fn grade(&self, quality: draw::Quality) -> &'static str {
        match (quality, self.zh) {
            (draw::Quality::Good, true) => "良好",
            (draw::Quality::Fair, true) => "偏弱",
            (draw::Quality::Weak, true) => "临界",
            (draw::Quality::Good, false) => "Good",
            (draw::Quality::Fair, false) => "Weak",
            (draw::Quality::Weak, false) => "Critical",
        }
    }

    pub fn radio_name(&self, radio: &Radio) -> String {
        format!("{} ({})", escape(&radio.ssid), radio.band.name())
    }

    /// `^ 3.7M  v 13.2M` for one client or link.
    pub fn flow(&self, up: Option<f64>, down: Option<f64>) -> String {
        format!(
            r#"<span class="dk-up">↑ {}</span><span class="dk-down">↓ {}</span>"#,
            or_none(up.map(draw::short)),
            or_none(down.map(draw::short))
        )
    }

    pub fn row(&self, label: &str, value: &str) -> String {
        format!("<div><dt>{label}</dt><dd>{value}</dd></div>")
    }

    /// A segmented choice; `act` receives the key of the pressed one.
    pub fn choice(&self, act: &str, current: &str, items: &[(&str, String)]) -> String {
        let buttons: String = items
            .iter()
            .map(|(key, label)| {
                format!(
                    r#"<button type="button" data-act="{act}:{key}" aria-pressed="{}">{label}</button>"#,
                    *key == current
                )
            })
            .collect();
        format!(r#"<div class="dk-choice" role="group">{buttons}</div>"#)
    }
}

pub fn speed(mbps: f64) -> String {
    if mbps >= 1000. {
        format!("{} GbE", mbps / 1000.)
    } else {
        format!("{mbps} Mbps")
    }
}

/// `198.51.100.2/24` without the prefix length.
pub fn address(cidr: &str) -> &str {
    cidr.split('/').next().unwrap_or(cidr)
}

pub fn empty(text: &str) -> String {
    format!(r#"<p class="dk-empty">{text}</p>"#)
}

/// The first entry of a list of strings.
pub fn strings_of<'a>(row: &'a crate::json::Json, key: &str) -> Option<&'a str> {
    super::state::list(row, key)
        .first()
        .and_then(crate::json::Json::as_str)
}
