//! Encode all runtime strings here. A pending edit counts against its own
//! wifi-iface, not the whole wireless package and not the parent radio.
use super::{
    Page, escape,
    state::{Network, Radio, encryption},
};
use crate::overview::num;
use std::fmt::Write as _;

const SPACE: &str = " <!---->";

pub(super) fn signal_icon(q: i64) -> &'static str {
    match q {
        ..0 => "none",
        0 => "000-000",
        1..25 => "000-025",
        25..50 => "025-050",
        50..75 => "050-075",
        _ => "075-100",
    }
}

pub(super) fn signal(
    p: &Page,
    quality: i64,
    rx: i64,
    noise: i64,
    mode: &str,
    large: bool,
) -> String {
    let icon = signal_icon(quality);
    let unit = p.t("dBm");
    let (title, reading) = if rx != 0 && noise != 0 {
        (
            format!(
                "{}: {rx} {unit} / {}: {noise} {unit} / {}: {} {unit}",
                p.t("Signal"),
                p.t("Noise"),
                p.t("SNR"),
                rx.saturating_sub(noise)
            ),
            format!("{rx}/{noise}\u{a0}{unit}"),
        )
    } else if rx != 0 {
        (
            format!("{} {rx} {unit}", p.t("Signal")),
            format!("{rx}\u{a0}{unit}"),
        )
    } else if quality < 0 {
        (
            p.t("Interface is disabled"),
            format!("<em><small>{}</small></em>", p.t("disabled")),
        )
    } else {
        let missing = p.t(match mode {
            "ap" => "No client associated",
            "sta" | "mesh" | "adhoc" => "Not associated",
            _ => "No RX signal",
        });
        if noise == 0 {
            (missing, format!("---\u{a0}{unit}"))
        } else {
            (
                format!("{missing} / {}: {noise} {unit}", p.t("Noise")),
                format!("---/{noise}\u{a0}{unit}"),
            )
        }
    };
    // LuCI emits the leading space as its own text node. Preserve the
    // boundary in CGI markup too: otherwise glyph shaping can move a
    // whole table column by 1/64 CSS px even with the same textContent.
    let (class, br) = if large {
        ("center", "<br>")
    } else {
        ("ifacebadge", SPACE)
    };
    format!(
        r#"<div class="{class}" title="{title}" data-signal="{rx}" data-noise="{noise}"><img src="/luci-static/resources/icons/signal-{icon}.svg"><span>{br}{reading}</span></div>"#
    )
}

fn item(p: &Page, key: &str, value: &str) -> String {
    format!(
        r#"<span class="nowrap"><strong>{}: </strong>{}</span>"#,
        p.t(key),
        escape(value)
    )
}

pub(super) fn radio(p: &Page, radio: &Radio) -> (String, String) {
    let icon = if radio.up() { "" } else { "_disabled" };
    let badge = format!(
        r#"<span class="ifacebadge"><img src="/luci-static/resources/icons/wifi{icon}.svg">{SPACE}{}</span>"#,
        escape(radio.id)
    );
    let mut title = escape(&radio.title());
    if title == "Generic unknown" {
        title = super::summary::band(radio).map_or_else(|| p.t("Wireless"), |b| format!("{b} GHz"));
    }
    let mut body = format!("<div><big><strong>{title}</strong></big><div>");
    if radio.up() {
        let nets = &radio.nets;
        let channel = nets
            .iter()
            .find_map(Network::channel)
            .unwrap_or_else(|| "?".into());
        let ghz = nets
            .iter()
            .find_map(Network::ghz)
            .unwrap_or_else(|| "?".into());
        let rate = nets
            .iter()
            .find_map(Network::rate)
            .unwrap_or_else(|| "?".into());
        body += &item(
            p,
            "Channel",
            &format!("{channel} ({ghz} {})", p.lang.tr("GHz")),
        );
        body += " | ";
        body += &item(p, "Bitrate", &format!("{rate} {}", p.lang.tr("Mbit/s")));
    } else {
        let _ = write!(body, "<em>{}</em>", p.t("Device is not active"));
    }
    body += "</div></div>";
    (badge, body)
}

fn inactive(p: &Page, disabled: bool) -> String {
    format!(
        "<em>{}</em>",
        p.t(if disabled {
            "Wireless is disabled"
        } else {
            "Wireless is not associated"
        })
    )
}

fn meter(p: &Page, net: &Network, off: bool, large: bool) -> String {
    let read = |key| num(net.info(), key).unwrap_or(0);
    signal(
        p,
        if off { -1 } else { net.quality() },
        read("signal"),
        read("noise"),
        net.mode(),
        large,
    )
}

pub(super) fn network(p: &Page, net: &Network, count: usize) -> (String, String) {
    let mesh = net.mode() == "mesh";
    let key = if mesh { "Mesh ID" } else { "SSID" };
    let mut body = format!(
        "<div>{} | {}<br>",
        item(p, key, net.ssid().unwrap_or("?")),
        item(p, "Mode", net.active_mode())
    );
    if count > 0 {
        let title = p
            .t("Interface has %d pending changes")
            .replace("%d", &count.to_string());
        let _ = write!(
            body,
            r##"<span class="nowrap"><a href="#" data-review>{title}</a></span>"##
        );
    } else if net.associated(net.disabled) {
        body += &item(p, "BSSID", net.bssid());
        body += " | ";
        body += &item(p, "Encryption", &encryption(net.info()));
        body += "<br>";
    } else {
        let _ = write!(
            body,
            r#"<span class="nowrap">{}</span>"#,
            inactive(p, net.disabled)
        );
    }
    body += "</div>";
    (meter(p, net, !net.up, false), body)
}

// The dialog tests the iface's own disable bit; the list folds in the
// radio switch and the meter in the list follows the netdev up flag.
pub(super) fn modal(p: &Page, net: &Network) -> String {
    let disabled = super::text(net.cfg, "disabled") == Some("1");
    let ssid = if net.mode() == "mesh" {
        "?"
    } else {
        net.ssid().unwrap_or("?")
    };
    let mut out = format!(
        r#"<span class="ifacebadge large" data-network="{}"><small>{}</small><span>{} | {}<br>"#,
        escape(net.id),
        meter(p, net, disabled, true),
        item(p, "Mode", net.active_mode()),
        item(p, "SSID", ssid)
    );
    if net.associated(disabled) {
        let channel = net.channel().unwrap_or_default();
        let freq = net.ghz().unwrap_or_else(|| "0".into());
        let rate = net.rate().unwrap_or_else(|| "0".into());
        let unit = p.lang.tr("dBm");
        let read = |key| num(net.info(), key).unwrap_or(0);
        for (key, value, sep) in [
            ("BSSID", net.bssid().to_string(), "<br>"),
            ("Encryption", encryption(net.info()), "<br>"),
            (
                "Channel",
                format!("{channel} ({freq} {})", p.lang.tr("GHz")),
                "<br>",
            ),
            (
                "Tx-Power",
                format!(
                    "{} {unit}",
                    num(net.info(), "txpower").map_or_else(|| "null".into(), |n| n.to_string())
                ),
                "<br>",
            ),
            ("Signal", format!("{} {unit}", read("signal")), " | "),
            ("Noise", format!("{} {unit}", read("noise")), "<br>"),
            ("Bitrate", format!("{rate} {}", p.lang.tr("Mbit/s")), " | "),
            ("Country", net.country().to_string(), ""),
        ] {
            out += &item(p, key, &value);
            out += sep;
        }
    } else {
        out += &inactive(p, disabled);
    }
    out += "</span></span>";
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icon_boundaries() {
        for (from, to, name) in [
            (-4, -1, "none"),
            (0, 0, "000-000"),
            (1, 24, "000-025"),
            (25, 49, "025-050"),
            (50, 74, "050-075"),
            (75, 105, "075-100"),
        ] {
            for v in from..=to {
                assert_eq!(signal_icon(v), name)
            }
        }
    }
}
