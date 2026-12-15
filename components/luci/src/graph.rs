//! The CGI owns translated markup, not a second topology cache. Templates
//! are inert until a user-authorized RPC result identifies an interface.
use crate::page::{Page, escape};
use crate::{
    bus::Call,
    overview::devices::{self, View},
    session::Session,
};
use std::fmt::Write as _;

pub const LOAD: &str = "admin/status/realtime/load";
pub const BANDWIDTH: &str = "admin/status/realtime/bandwidth";
pub const WIRELESS: &str = "admin/status/realtime/wireless";

#[derive(Clone, Copy)]
enum Chart {
    Load,
    Bandwidth,
    Signal,
    Rate,
}

impl Chart {
    fn lines(self) -> &'static [(&'static str, &'static str, &'static str)] {
        match self {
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
        for &(id, _, color) in self.lines() {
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
                let name = if matches!(self, Self::Load) {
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

pub fn render(page: &Page<'_>, path: &str, bus: &mut impl Call, session: &Session) -> String {
    let (mode, title, description) = match path {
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
    if path == LOAD {
        let _ = write!(
            out,
            r#"<div class="cbi-map" id="map">{heading}<div class="cbi-section">"#
        );
        Chart::Load.render(page, &mut out);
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
