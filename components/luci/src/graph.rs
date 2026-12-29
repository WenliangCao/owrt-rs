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

#[cfg(test)]
#[path = "graph_tests.rs"]
mod tests;

pub fn is_graph(route: &str) -> bool {
    matches!(route, LOAD | BANDWIDTH | CONNECTIONS | WIRELESS)
}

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
                ("load01", "1 Minute Load:", "blue"),
                ("load05", "5 Minute Load:", "green"),
                ("load15", "15 Minute Load:", "amber"),
            ],
            Self::Bandwidth => &[("rx", "Inbound:", "green"), ("tx", "Outbound:", "blue")],
            Self::Signal => &[("rssi", "Signal:", "blue"), ("noise", "Noise:", "red")],
            Self::Rate => &[("rate", "Phy Rate:", "green")],
        }
    }

    fn render(self, page: &Page<'_>, out: &mut String) {
        let (title, scale) = match self {
            Self::Connections => (
                page.label("Connections by protocol", "各协议连接数")
                    .to_owned(),
                "scale",
            ),
            Self::Load => (page.label("Load averages", "平均负载").to_owned(), "scale"),
            Self::Bandwidth => (
                page.label("Interface traffic", "接口实时吞吐").to_owned(),
                "scale",
            ),
            Self::Signal => (page.t("Signal"), "scale"),
            Self::Rate => (page.t("Phy Rate"), "scale2"),
        };
        let mirrored = matches!(self, Self::Bandwidth);
        let _ = write!(
            out,
            r#"<section class="rt-plot view-card" data-state="loading"><div class="rt-title"><h3>{title}</h3><small id="{scale}"></small></div><figure class="rt-graph"><svg width="100%" height="100%" role="img" aria-label="{title}" xmlns="http://www.w3.org/2000/svg"><svg class="rt-series" width="100%" height="100%" preserveAspectRatio="none">"#
        );
        // The SVG paints TCP first, despite UDP being the first value and legend.
        let layers = self.lines();
        for (index, line) in layers.iter().enumerate() {
            let (id, _, color) = if matches!(self, Self::Connections) && index < 2 {
                layers[1 - index]
            } else {
                *line
            };
            if matches!(self, Self::Bandwidth | Self::Signal | Self::Rate) {
                let _ = write!(out, r#"<path id="{id}" class="{color}"></path>"#);
            } else {
                let _ = write!(
                    out,
                    r#"<polyline id="{id}" class="{color}" points=""></polyline>"#
                );
            }
        }
        out.push_str("</svg>");
        for y in [25, 50, 75] {
            let _ = write!(out, r#"<line x1="0" y1="{y}%" x2="100%" y2="{y}%"></line>"#);
            if !mirrored {
                let _ = write!(
                    out,
                    r#"<text id="label_{}" x="8" y="{}%"></text>"#,
                    100 - y,
                    y - 2
                );
            }
        }
        out.push_str("</svg>");
        if mirrored {
            let _ = write!(
                out,
                r#"<input data-sample type="range" aria-label="{}" min="0" hidden><div class="hl-chart-probe" aria-hidden="true" hidden><span class="blue"></span><span class="green"></span></div>"#,
                page.label("Inspect traffic samples", "查看流量样本")
            );
        }
        let _ = write!(
            out,
            r#"<div class="rt-status" role="status"><span class="rt-loading">{}</span><span class="rt-empty">{}</span><span class="rt-error">{}</span></div></figure><table class="rt-values"><tbody>"#,
            page.t("Collecting data..."),
            page.t("No information available"),
            page.label("Refresh failed", "刷新失败")
        );
        for &(id, label, color) in layers {
            let _ = write!(out, r#"<tr class="{color}">"#);
            for (key, caption) in [("cur", label), ("avg", "Average:"), ("peak", "Peak:")] {
                let name = if matches!(self, Self::Load | Self::Connections) {
                    let id = if id == "other" { "otr" } else { id };
                    format!("lb_{id}_{key}")
                } else {
                    format!("{id}_bw_{key}")
                };
                let _ = write!(
                    out,
                    r#"<td><strong>{}</strong><span id="{name}">—</span></td>"#,
                    page.t(caption)
                );
            }
            out.push_str("</tr>");
        }
        out.push_str("</tbody></table></section>");
    }
}

fn controls(page: &Page<'_>, out: &mut String) {
    let _ = write!(
        out,
        r#"<div id="settings-row"><span class="filter"><input id="filter-connections" type="text" aria-label="{4}" placeholder="192.168.1.15 / UDP 1.15 / :443" class="cbi-input-text table-filter"></span><button class="btn cbi-button cbi-button-apply toggle-lookups" data-enable="{0}" data-disable="{1}">{0}</button></div><div class="cbi-section-node"><table class="table" id="connections" data-sort-pairs data-packets="{2}" data-empty="{3}" data-error="{5}"><tbody><tr class="tr table-titles">"#,
        page.t("Enable DNS lookups"),
        page.t("Disable DNS lookups"),
        page.t("Pkts."),
        page.t("No information available"),
        page.label("Search connections", "搜索实时连接"),
        page.label("Could not refresh connections", "无法刷新连接列表")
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
        r#"</tr><tr class="tr placeholder"><td class="td" colspan="5"><em>{}</em></td></tr></tbody></table></div>
<dialog id="flow-detail" aria-labelledby="flow-title" aria-describedby="flow-subtitle" closedby="any">
<div class="flow-head"><div><div id="flow-title"></div><div id="flow-subtitle"></div></div><button type="button" autofocus aria-label="{}" data-close><svg aria-hidden="true" width="15" height="15" viewBox="0 0 15 15"><path d="m3.5 3.5 8 8m0-8-8 8" stroke="currentColor" stroke-linecap="round"/></svg></button></div>
<dl><div><dt>{}</dt><dd id="flow-source"></dd></div><div><dt>{}</dt><dd id="flow-destination"></dd></div><div><dt>{}</dt><dd id="flow-total"></dd></div><div><dt>{}</dt><dd id="flow-packets"></dd></div></dl>
<div class="flow-actions"><span>{}</span><button type="button" data-search>{}</button></div></dialog>"#,
        page.t("Collecting data..."),
        page.label("Close", "关闭"),
        page.t("Source"),
        page.t("Destination"),
        page.label("Total traffic", "累计流量"),
        page.label("Packets", "数据包"),
        page.label("Snapshot at opening", "打开时的快照"),
        page.label("Search by source IP", "用来源 IP 搜索")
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
        } else {
            let _ = write!(
                out,
                r#"<p class="rt-no-device view-card empty-state" role="status">{}</p>"#,
                page.label("No interfaces available for monitoring", "没有可监控的接口")
            );
        }
        let _ = write!(
            out,
            r#"<div data-loading="{}"></div></div><template><div class="cbi-section">"#,
            page.t("Collecting data...")
        );
        if path == WIRELESS {
            Chart::Signal.render(page, &mut out);
            Chart::Rate.render(page, &mut out);
        } else {
            Chart::Bandwidth.render(page, &mut out);
        }
        out.push_str("</div></template>");
    }
    out.push_str("</div>");
    out
}
