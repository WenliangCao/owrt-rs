//! Radios and channels: what each radio does, who shares its air, and how well
//! every wireless client hears it.

use super::draw::Quality;
use super::home::density;
use super::state::{Band, Radio, list, num, text};
use super::view::{Scene, empty, or_none};
use crate::html::escape;
use crate::json::Json;
use std::fmt::Write as _;

/// A network heard in a scan, on the channel numbering of its band.
struct Heard {
    ssid: String,
    center: f64,
    width: f64,
    signal: i64,
}

/// The middle of the block which a wide channel occupies.
fn center(channel: f64, width: f64) -> f64 {
    let blocks: &[f64] = match width as u32 {
        80 => &[42., 58., 106., 122., 138., 155., 171.],
        160 => &[50., 114., 163.],
        40 if channel >= 36. => {
            // Pairs start at 36, and again at 149 with an odd offset.
            let first = if channel >= 149. { 149. } else { 36. };
            return first + ((channel - first) / 8.).floor() * 8. + 2.;
        }
        _ => return channel,
    };
    blocks
        .iter()
        .copied()
        .find(|c| (c - channel).abs() <= width / 10.)
        .unwrap_or(channel)
}

fn heard(reply: &Json, band: Band) -> Vec<Heard> {
    let code = match band {
        Band::Two => 2.,
        Band::Five => 5.,
        Band::Six => 6.,
        _ => return Vec::new(),
    };
    list(reply, "results")
        .iter()
        .filter(|row| num(row, "band") == Some(code))
        .filter_map(|row| {
            let channel = num(row, "channel")?;
            let vht = |key| row.get("vht_operation").and_then(|v| num(v, key));
            let ht = row.get("ht_operation");
            let (center, width) = match (vht("channel_width"), vht("center_freq_1")) {
                (Some(w), Some(c)) if (80. ..=160.).contains(&w) && c > 0. => (c, w),
                _ => match ht.map(|h| text(h, "secondary_channel_offset")) {
                    Some("above") => (channel + 2., 40.),
                    Some("below") => (channel - 2., 40.),
                    _ => (channel, 20.),
                },
            };
            Some(Heard {
                ssid: text(row, "ssid").to_owned(),
                center,
                width,
                signal: num(row, "signal")? as i64,
            })
        })
        .collect()
}

/// Neighbours whose channel block overlaps ours.
fn overlapping<'a>(radio: &Radio, all: &'a [Heard]) -> Vec<&'a Heard> {
    let Some(channel) = radio.channel.map(|c| c as f64) else {
        return Vec::new();
    };
    let width = f64::from(radio.width);
    let own = center(channel, width);
    all.iter()
        .filter(|h| (h.center - own).abs() * 5. < (h.width + width) / 2.)
        .collect()
}

/// (first, last) channel number and the labelled ones.
fn scale(band: Band) -> (f64, f64, &'static [f64]) {
    match band {
        Band::Two => (-1., 15., &[1., 6., 11., 13.]),
        Band::Six => (1., 233., &[1., 33., 65., 97., 129., 161., 193., 225.]),
        _ => (
            32.,
            181.,
            &[36., 52., 64., 100., 116., 132., 149., 165., 177.],
        ),
    }
}

const FLOOR: f64 = -98.;
const TOP: f64 = -20.;

fn hump(x: impl Fn(f64) -> f64, center: f64, width: f64, signal: f64) -> String {
    let y = |dbm: f64| 210. - (dbm.clamp(FLOOR, TOP) - FLOOR) / (TOP - FLOOR) * 196.;
    let half = width / 10.;
    let (a, b, c, d) = (
        x(center - half * 1.12),
        x(center - half * 0.82),
        x(center + half * 0.82),
        x(center + half * 1.12),
    );
    let (base, top) = (y(FLOOR), y(signal));
    let (l, r) = ((a + b) / 2., (c + d) / 2.);
    format!(
        "M{a:.1} {base:.1}C{l:.1} {base:.1} {l:.1} {top:.1} {b:.1} {top:.1}L{c:.1} {top:.1}C{r:.1} {top:.1} {r:.1} {base:.1} {d:.1} {base:.1}"
    )
}

fn spectrum(scene: &Scene<'_>, radio: &Radio, all: Option<&[Heard]>) -> String {
    let (first, last, ticks) = scale(radio.band);
    let x = |channel: f64| (channel - first) / (last - first) * 1000.;
    let mut out = String::from(
        r#"<div class="dk-spectrum"><svg viewBox="0 0 1000 214" preserveAspectRatio="none" aria-hidden="true">"#,
    );
    for dbm in [-30., -50., -70., -90.] {
        let y = 210. - (dbm - FLOOR) / (TOP - FLOOR) * 196.;
        let _ = write!(out, r#"<path class="dk-grid" d="M0 {y:.1}H1000"/>"#);
    }
    if let Some(noise) = radio.noise {
        let y = 210. - (noise as f64 - FLOOR) / (TOP - FLOOR) * 196.;
        let _ = write!(out, r#"<path class="dk-noise" d="M0 {y:.1}H1000"/>"#);
    }
    let mut labels = String::new();
    for item in all.unwrap_or_default() {
        let _ = write!(
            out,
            r#"<path class="dk-heard" d="{}"/>"#,
            hump(x, item.center, item.width, item.signal as f64)
        );
    }
    // Name only the strongest: weak names would overlap into noise.
    let mut loud: Vec<_> = all.unwrap_or_default().iter().collect();
    loud.sort_by_key(|h| std::cmp::Reverse(h.signal));
    let mut taken: Vec<(f64, f64)> = Vec::new();
    for item in loud.iter().filter(|h| !h.ssid.is_empty()).take(12) {
        let at = (x(item.center), item.signal as f64);
        if taken
            .iter()
            .any(|(a, b)| (a - at.0).abs() < 90. && (b - at.1).abs() < 7.)
        {
            continue;
        }
        taken.push(at);
        let _ = write!(
            labels,
            r#"<span style="left:{:.1}%;top:{:.1}%">{}</span>"#,
            at.0 / 10.,
            (210. - (at.1.clamp(FLOOR, TOP) - FLOOR) / (TOP - FLOOR) * 196.) / 214. * 100.,
            escape(&item.ssid)
        );
    }
    if let Some(channel) = radio.channel {
        let width = f64::from(radio.width);
        let middle = center(channel as f64, width);
        let _ = write!(
            out,
            r#"<path class="dk-own" d="{}"/>"#,
            hump(x, middle, width, -34.)
        );
        let _ = write!(
            labels,
            r#"<b style="left:clamp(76px,{:.1}%,100% - 76px)">{} · CH {channel}</b>"#,
            x(middle) / 10.,
            scene.radio_name(radio)
        );
    }
    out.push_str("</svg>");
    out.push_str(&labels);
    out.push_str(r#"<div class="dk-marks">"#);
    for tick in ticks {
        let _ = write!(
            out,
            r#"<span style="left:{:.1}%">{tick}</span>"#,
            x(*tick) / 10.
        );
    }
    out.push_str("</div></div>");
    out
}

fn verdict(scene: &Scene<'_>, neighbours: Option<usize>) -> (&'static str, String) {
    let text = |en, zh| scene.t(en, zh).to_owned();
    match neighbours {
        None => ("", text("not scanned", "未扫描")),
        Some(0) => ("good", text("Clear", "洁净")),
        Some(1..=3) => ("good", text("Fine", "良好")),
        Some(4..=8) => ("fair", text("Shared", "一般")),
        Some(_) => ("weak", text("Crowded", "拥挤")),
    }
}

pub fn render(scene: &Scene<'_>) -> String {
    let radios = scene.board.radios();
    if radios.is_empty() {
        return format!(
            r#"<div class="dk dk-radio">{}</div>"#,
            empty(scene.t(
                "No radio was reported. Check that Wi-Fi is enabled.",
                "没有读到无线信息，请检查无线是否开启。"
            ))
        );
    }
    let scans: Vec<Option<Vec<Heard>>> = radios
        .iter()
        .map(|r| scene.board.scans.get(&r.dev).map(|s| heard(s, r.band)))
        .collect();
    let stations: Vec<_> = scene
        .clients
        .iter()
        .filter(|c| c.signal.is_some())
        .collect();
    let mut facts = String::new();
    let mut rows = String::new();
    for (radio, scan) in radios.iter().zip(&scans) {
        let near = scan.as_ref().map(|all| overlapping(radio, all));
        let (class, word) = verdict(scene, near.as_ref().map(Vec::len));
        let own: Vec<_> = stations.iter().filter(|c| c.via == radio.dev).collect();
        let channel = or_none(radio.channel.map(|c| c.to_string()));
        let noise = or_none(radio.noise.map(|n| format!("{n} dBm")));
        let _ = write!(
            facts,
            r#"<div><span>{} {}</span><b><i class="dk-q {class}">{word}</i><small>CH {channel}</small></b><em>{} {noise} · {} MHz</em></div>"#,
            radio.band.name(),
            scene.t("channel", "信道"),
            scene.t("noise", "底噪"),
            radio.width
        );
        let mut wps = String::new();
        if let Some(action) = list(scene.board.base(), "radio_actions")
            .iter()
            .find(|a| text(a, "dev") == radio.dev && !text(a, "wps").is_empty())
        {
            let label = if action.get("active") == Some(&Json::Bool(true)) {
                scene.t("Stop WPS", "停止 WPS")
            } else {
                scene.t("Start WPS", "启动 WPS")
            };
            wps = format!(
                r#"<button type="button" class="dk-button" data-radio="{}">{label}</button>"#,
                escape(text(action, "wps"))
            );
        }
        let best = own
            .iter()
            .filter_map(|c| c.link)
            .fold(0f64, |m, (down, _)| m.max(down));
        let _ = write!(
            rows,
            r#"<div class="dk-row" data-key="{}"><span><b>{}</b><small>{} · {} {}</small>{wps}</span><span>{}</span><span><b>CH {channel} / {} MHz</b><small>{} MHz</small></span><span>{}</span><span>{noise}</span><span>{}</span><span>{}</span><span><i class="dk-badge {class}">{word}</i></span></div>"#,
            escape(&radio.dev),
            scene.radio_name(radio),
            escape(&radio.dev),
            own.len(),
            scene.t("clients", "台终端"),
            escape(&radio.mode),
            radio.width,
            or_none(radio.frequency.map(|f| f.to_string())),
            or_none(radio.power.map(|p| format!("{p} dBm"))),
            if best > 0. {
                format!("{:.0} Mbps", best / 1000.)
            } else {
                "—".into()
            },
            match &near {
                None => "—".to_owned(),
                Some(near) => near.iter().map(|h| h.signal).max().map_or(
                    format!("0 {}", scene.t("networks", "个")),
                    |s| format!("{} {} ({s} dBm)", near.len(), scene.t("networks", "个"))
                ),
            },
        );
    }
    let weak = stations
        .iter()
        .filter(|c| c.signal.is_some_and(|s| Quality::of(s) == Quality::Weak))
        .count();
    let average =
        stations.iter().filter_map(|c| c.signal).sum::<i64>() as f64 / stations.len().max(1) as f64;
    let _ = write!(
        facts,
        r#"<div><span>{}</span><b>{}<small>dBm</small></b><em>{} {}</em></div><div><span>{}</span><b class="dk-q {}">{weak}<small>{}</small></b><em>{}</em></div>"#,
        scene.t("Average signal", "平均信号"),
        if stations.is_empty() {
            "—".into()
        } else {
            format!("{average:.0}")
        },
        stations.len(),
        scene.t("wireless clients", "台无线终端"),
        scene.t("Weak clients", "弱信号终端"),
        if weak == 0 { "good" } else { "weak" },
        scene.t("clients", "台"),
        scene.t("below -72 dBm", "低于 -72 dBm"),
    );
    let shown = radios
        .iter()
        .position(|r| r.band == scene.ui.band)
        .unwrap_or_default();
    let tabs: Vec<_> = radios
        .iter()
        .map(|r| (r.band.name(), r.band.name().to_owned()))
        .collect();
    let scan_label = if scene.ui.scanning {
        scene.t("Scanning…", "正在扫描…")
    } else if scans.iter().any(Option::is_some) {
        scene.t("Scan again", "重新扫描")
    } else {
        scene.t("Scan neighbours", "扫描周边网络")
    };
    let mut out = format!(
        r#"<div class="dk dk-radio"><div class="dk-factbar">{facts}</div><section class="dk-panel"><div class="dk-hd"><h3>{}</h3><button type="button" class="dk-button" data-act="scan"{}>{scan_label}</button></div><div class="dk-table dk-radios"><div class="dk-head"><span>{}</span><span>{}</span><span>{}</span><span>{}</span><span>{}</span><span>{}</span><span>{}</span><span>{}</span></div>{rows}</div></section><div class="dk-pair wide"><section class="dk-panel"><div class="dk-hd"><h3>{}</h3>{}</div>{}<p class="dk-hint">{}</p></section>{}</div>"#,
        scene.t("Radios and interference", "射频与干扰"),
        if scene.ui.scanning { " disabled" } else { "" },
        scene.t("Network", "网络与接口"),
        scene.t("Mode", "模式"),
        scene.t("Channel / width", "信道 / 频宽"),
        scene.t("Power", "发射功率"),
        scene.t("Noise", "底噪"),
        scene.t("Best link", "最高协商"),
        scene.t("Overlapping", "同频邻居"),
        scene.t("Verdict", "评估"),
        scene.t("Spectrum", "频谱与信道"),
        scene.choice("band", radios[shown].band.name(), &tabs),
        spectrum(scene, &radios[shown], scans[shown].as_deref()),
        if scans[shown].is_some() {
            scene.t(
                "Grey: networks heard in the last scan. Blue: this router.",
                "灰色是上次扫描听到的邻居，蓝色是本机。",
            )
        } else {
            scene.t(
                "Only this router is drawn until you scan. A scan can interrupt Wi-Fi for a few seconds.",
                "扫描前只画出本机。扫描会让无线短暂停顿几秒。",
            )
        },
        density(scene),
    );
    let _ = write!(
        out,
        r#"<section class="dk-panel"><div class="dk-hd"><h3>{}<small>{}</small></h3></div><div class="dk-table dk-air-table"><div class="dk-head"><span>{}</span><span>{}</span><span>{}</span><span>{}</span><span>{}</span></div>"#,
        scene.t("Client signal", "无线终端信号"),
        stations.len(),
        scene.t("Client", "终端"),
        scene.t("Network", "接入"),
        scene.t("Negotiated", "协商速率"),
        scene.t("Signal", "信号"),
        scene.t("Live", "实时速率"),
    );
    // Weakest first: those are the ones worth acting on.
    let mut order = stations;
    order.sort_by_key(|c| c.signal);
    for client in order {
        let quality = Quality::of(client.signal.unwrap_or_default());
        let (via, ssid) = scene.via(client);
        let _ = write!(
            out,
            r#"<div class="dk-row" data-key="{mac}" data-act="client:{mac}"><span class="dk-who">{}<span><b>{}</b><small>{}</small></span></span><span><b>{via}</b><small>{ssid}</small></span><span><b>{}</b><small>{} {}</small></span><span>{} <i class="dk-badge {}">{}</i></span><span class="dk-live">{}</span></div>"#,
            client.kind.art(),
            scene.name(client),
            escape(&client.ip),
            or_none(
                client
                    .link
                    .map(|(down, _)| format!("{:.0} Mbps", down / 1000.))
            ),
            generation(&client.mode),
            or_none(client.width.map(|w| format!("{w} MHz"))),
            scene.signal(client),
            quality.class(),
            scene.grade(quality),
            scene.flow(client.rate.map(|r| r.up), client.rate.map(|r| r.down)),
            mac = escape(&client.mac),
        );
    }
    out.push_str("</div></section></div>");
    out
}

pub fn generation(mode: &str) -> &'static str {
    match mode {
        "eht" => "Wi-Fi 7",
        "he" => "Wi-Fi 6",
        "vht" => "Wi-Fi 5",
        "ht" => "Wi-Fi 4",
        _ => "Wi-Fi",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    #[test]
    fn a_wide_channel_is_drawn_over_its_whole_block() {
        for (channel, width, middle) in [
            (48., 80., 42.),
            (36., 80., 42.),
            (149., 80., 155.),
            (52., 160., 50.),
            (44., 40., 46.),
            (149., 40., 151.),
            (6., 20., 6.),
            (165., 20., 165.),
        ] {
            assert_eq!(center(channel, width), middle, "{channel}/{width}");
        }
    }

    #[test]
    fn only_networks_in_the_same_block_count_as_neighbours() {
        let reply = parse(
            r#"{"results":[
             {"ssid":"a","band":5,"channel":36,"signal":-60,"vht_operation":{"channel_width":80,"center_freq_1":42}},
             {"ssid":"b","band":5,"channel":52,"signal":-50},
             {"ssid":"c","band":5,"channel":44,"signal":-80},
             {"ssid":"d","band":2,"channel":6,"signal":-40}]}"#,
        )
        .unwrap();
        let board = super::super::state::tests::board();
        let five = board
            .radios()
            .into_iter()
            .find(|r| r.band == Band::Five)
            .unwrap();
        let all = heard(&reply, Band::Five);
        assert_eq!(all.len(), 3);
        let near: Vec<_> = overlapping(&five, &all)
            .iter()
            .map(|h| h.ssid.as_str())
            .collect();
        assert_eq!(near, ["a", "c"]);
    }
}
