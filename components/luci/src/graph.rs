//! Static graph geometry and translated table. Data labels remain text
//! nodes; no server or network response is parsed as SVG by the browser.

use crate::page::Page;
use std::fmt::Write as _;

pub const LOAD: &str = "admin/status/realtime/load";

pub fn load(page: &Page<'_>) -> String {
    let mut out = format!(
        r#"<div id="view" data-load="" data-window="{}"><div class="cbi-map" id="map"><h2>{}</h2><div class="cbi-map-descr">{}</div><div class="cbi-section">"#,
        page.t("(%d minute window, %d second interval)"),
        page.t("System load"),
        page.t("Load Average is a metric that is used by Linux to keep track of system resources.")
    );
    let lines = [
        ("load01", "1 Minute Load:", "#f00", "#ff0000"),
        ("load05", "5 Minute Load:", "#f60", "#ff6600"),
        ("load15", "15 Minute Load:", "#fa0", "#ffaa00"),
    ];
    out.push_str(r#"<div style="width:100%;height:300px;border:1px solid #000;background:#fff"><svg width="100%" height="100%" version="1.1" xmlns="http://www.w3.org/2000/svg">"#);
    for (id, _, _, color) in lines {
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
    out.push_str(r#"</svg></div><div class="right"><small id="scale">-</small></div><br><table class="table" style="width:100%;table-layout:fixed">"#);
    for (id, label, color, _) in lines {
        out.push_str(r#"<tr class="tr">"#);
        for (key, caption) in [("cur", label), ("avg", "Average:"), ("peak", "Peak:")] {
            out.push_str(r#"<td class="td right top"><strong"#);
            if key == "cur" {
                let _ = write!(out, r#" style="border-bottom:2px solid {color}""#);
            }
            let _ = write!(
                out,
                r#">{}</strong></td><td class="td" id="lb_{id}_{key}">0.00</td>"#,
                page.t(caption)
            );
        }
        out.push_str("</tr>");
    }
    out.push_str("</table></div></div></div>");
    out
}
