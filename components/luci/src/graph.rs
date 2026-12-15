//! The CGI owns translated markup, not a second topology cache. Templates
//! are inert until a user-authorized RPC result identifies an interface.
use crate::page::{Page, escape};
use crate::{
    bus::Call,
    overview::devices::{self, View},
    session::Session,
};
use std::fmt::Write as _;

pub const CONNECTIONS: &str = "admin/status/realtime/connections";
pub const LOAD: &str = "admin/status/realtime/load";
pub const BANDWIDTH: &str = "admin/status/realtime/bandwidth";
pub const WIRELESS: &str = "admin/status/realtime/wireless";

#[derive(Clone, Copy)]
enum Chart {
    Connections,
    Load,
    Bandwidth,
    Signal,
    Rate,
}

impl Chart {
    fn lines(self) -> &'static [(&'static str, &'static str, &'static str)] {
        match self {
            Self::Connections => &[
                ("udp", "UDP:", "blue"),
                ("tcp", "TCP:", "green"),
                ("other", "Other:", "red"),
            ],
            Self::Load => &[
                ("load01", "1 Minute Load:", "#ff0000"),
                ("load05", "5 Minute Load:", "#ff6600"),
                ("load15", "15 Minute Load:", "#ffaa00"),
            ],
            Self::Bandwidth => &[("rx", "Inbound:", "blue"), ("tx", "Outbound:", "green")],
            Self::Signal => &[("rssi", "Signal:", "blue"), ("noise", "Noise:", "red")],
            Self::Rate => &[("rate", "Phy Rate:", "green")],
        }
    }

    fn render(self, page: &Page<'_>, out: &mut String) {
        out.push_str(r#"<div style="width:100%;height:300px;border:1px solid #000;background:#fff"><svg width="100%" height="100%" version="1.1" xmlns="http://www.w3.org/2000/svg">"#);
        // The SVG paints TCP first, despite UDP being the first value and legend.
        let layers = self.lines();
        for (index, line) in layers.iter().enumerate() {
            let (id, _, color) = if matches!(self, Self::Connections) && index < 2 {
                layers[1 - index]
            } else {
                *line
            };
            let _ = write!(
                out,
                r#"<polyline id="{id}" points="" style="fill:{color};fill-opacity:0.4;stroke:{color};stroke-width:1"></polyline>"#
            );
        }
        for y in [25, 50, 75] {
            let _ = write!(
                out,
                r#"<line x1="0" y1="{y}%" x2="100%" y2="{y}%" style="stroke:black;stroke-width:0.1"></line><text id="label_{}" x="20" y="{}%" style="fill:#eee; font-size:9pt; font-family:sans-serif; text-shadow:1px 1px 1px #000"> </text>"#,
                100 - y,
                y - 1
            );
        }
        let scale = if matches!(self, Self::Rate) {
            "scale2"
        } else {
            "scale"
        };
        let _ = write!(
            out,
            r#"</svg></div><div class="right"><small id="{scale}">-</small></div><br><table class="table" style="width:100%;table-layout:fixed">"#
        );
        let initial = match self {
            Self::Connections => "0".to_owned(),
            Self::Load => "0.00".to_owned(),
            Self::Bandwidth => "0 bit/s<br>(0 B/s)".to_owned(),
            Self::Signal => format!("0 {}", page.t("dBm")),
            Self::Rate => format!("0 {}", page.t("Mbit/s")),
        };
        for &(id, label, color) in self.lines() {
            out.push_str(r#"<tr class="tr">"#);
            for (key, caption) in [("cur", label), ("avg", "Average:"), ("peak", "Peak:")] {
                out.push_str(r#"<td class="td right top"><strong"#);
                if key == "cur" {
                    let _ = write!(out, r#" style="border-bottom:2px solid {color}""#);
                }
                let name = if matches!(self, Self::Load | Self::Connections) {
                    let id = if id == "other" { "otr" } else { id };
                    format!("lb_{id}_{key}")
                } else {
                    format!("{id}_bw_{key}")
                };
                let _ = write!(
                    out,
                    r#">{}</strong></td><td class="td" id="{name}">{initial}</td>"#,
                    page.t(caption)
                );
            }
            out.push_str("</tr>");
        }
        out.push_str("</table>");
    }
}

fn controls(page: &Page<'_>, out: &mut String) {
    let _ = write!(
        out,
        r#"<br><div id="settings-row" style="display: flex"><span class="filter" style="flex: auto"><input id="filter-connections" type="text" placeholder="192.168.1.15 / UDP 1.15 / :443" class="cbi-input-text" style="width: 100%"></span><span class="right" style="flex: auto"><button class="btn cbi-button cbi-button-apply toggle-lookups" data-enable="{0}" data-disable="{1}">{0}</button></span></div><br><div class="cbi-section-node"><table class="table" id="connections" data-sort-pairs data-packets="{2}" data-empty="{3}"><tbody><tr class="tr table-titles">"#,
        page.t("Enable DNS lookups"),
        page.t("Disable DNS lookups"),
        page.t("Pkts."),
        page.t("No information available")
    );
    for (class, heading) in [
        ("col-2 hide-xs", "Network"),
        ("col-2", "Protocol"),
        ("col-7", "Source"),
        ("col-7", "Destination"),
        ("col-4", "Transfer"),
    ] {
        let _ = write!(out, r#"<th class="th {class}">{}</th>"#, page.t(heading));
    }
    let _ = write!(
        out,
        r#"</tr><tr class="tr placeholder"><td class="td"><em>{}</em></td></tr></tbody></table></div>"#,
        page.t("Collecting data...")
    );
}

pub fn render(page: &Page<'_>, path: &str, bus: &mut impl Call, session: &Session) -> String {
    let (mode, title, description) = match path {
        CONNECTIONS => (
            "conntrack",
            "Connections",
            "This page displays the active connections via this device.",
        ),
        BANDWIDTH => (
            "interface",
            "Bandwidth",
            "This page displays the bandwidth used for all available physical interfaces.",
        ),
        WIRELESS => (
            "wireless",
            "Wireless",
            "This page displays the wireless metrics for each available radio interface.",
        ),
        _ => (
            "load",
            "System load",
            "Load Average is a metric that is used by Linux to keep track of system resources.",
        ),
    };
    let mut out = format!(
        r#"<div id="view" data-graph="{mode}" data-window="{}" data-signal="{}" data-rate="{}">"#,
        page.t("(%d minute window, %d second interval)"),
        page.t("dBm"),
        page.t("Mbit/s")
    );
    let heading = format!(
        r#"<h2>{}</h2><div class="cbi-map-descr">{}</div>"#,
        page.t(title),
        page.t(description)
    );
    if matches!(path, LOAD | CONNECTIONS) {
        let _ = write!(
            out,
            r#"<div class="cbi-map" id="map">{heading}<div class="cbi-section">"#
        );
        if path == CONNECTIONS {
            Chart::Connections.render(page, &mut out);
            controls(page, &mut out);
        } else {
            Chart::Load.render(page, &mut out);
        }
        out.push_str("</div></div>");
    } else {
        let view = if path == WIRELESS {
            View::Wireless
        } else {
            View::Bandwidth
        };
        let endpoints = devices::read(bus, session, view);
        let _ = write!(out, r#"{heading}<div class="cbi-map" id="map">"#);
        if !endpoints.is_empty() {
            out.push_str(r#"<ul class="cbi-tabmenu">"#);
            for endpoint in endpoints {
                let _ = write!(
                    out,
                    r##"<li data-tab="{}" data-radio="{}"><a href="#">{}</a></li>"##,
                    escape(&endpoint.name),
                    endpoint.radio,
                    escape(&endpoint.title)
                );
            }
            out.push_str("</ul>");
        }
        out.push_str(r#"<div></div></div><template><div class="cbi-section">"#);
        if path == WIRELESS {
            Chart::Signal.render(page, &mut out);
            out.push_str("<br>");
            Chart::Rate.render(page, &mut out);
        } else {
            Chart::Bandwidth.render(page, &mut out);
        }
        // This empty Bootstrap block participates in margin collapse.
        // Without it the footer shifts by 18 px on both chart pages.
        out.push_str(r#"<div class="cbi-section-create"></div></div></template>"#);
    }
    out.push_str("</div>");
    out
}
