//! Hostapd radio configuration. Only the wpad-facing text protocol lives
//! here: hostapd still decides how to apply a changed set of BSSes.
use super::{
    model::{Device, Lines},
    phy::{Band, Caps, Wiphy},
    schema::Fields,
    Result,
};
use owrt_ubus::json::Json;

pub(super) fn radio(d: &Device, phy: &Wiphy) -> Result<Lines> {
    let mut c = d.fields.clone();
    let mut out = Lines::default();
    let mask = "log_mlme log_iapp log_driver log_wpa log_radius log_8021x log_80211"
        .split_whitespace()
        .fold(0, |bits, k| (bits << 1) | i32::from(c.enabled(k)));
    out.line("driver", "nl80211");
    for key in ["logger_syslog", "logger_stdout"] {
        out.line(key, mask);
        out.line(&format!("{key}_level"), c.number("log_level"));
    }
    if let Some(country) = &d.country {
        c.set("country_code", country);
    }
    if c.has("country_code") {
        if d.band.mode() != "a" {
            c.remove("ieee80211h");
        }
        out.keys(&c, "country_code country3 ieee80211h");
        if c.enabled("ieee80211d") {
            out.keys(&c, "ieee80211d local_pwr_constraint spectrum_mgmt_required");
        }
    }
    rates(d, &mut out);
    out.keys(&c, "beacon_int beacon_rate rnr_beacon noscan");
    if c.enabled("airtime_mode") {
        out.keys(&c, "airtime_mode");
    }
    out.keys(&c,"rssi_reject_assoc_rssi rssi_reject_assoc_timeout rssi_ignore_probe_request iface_max_num_sta acs_chan_bias acs_exclude_dfs");
    // The pinned script ORs the feature bit into the value. Preserve the
    // resulting presence for 5 GHz; wpad and the driver remain authoritative.
    if d.band == Band::Ghz5 {
        out.line(
            "enable_background_radar",
            i32::from(c.enabled("enable_background_radar")),
        );
    }
    out.keys(&c, "min_tx_power");
    out.line("hw_mode", d.band.mode());
    out.line("channel", d.channel);
    out.keys(&c, "rts_threshold chanlist");
    if d.band != Band::Ghz60 {
        match c.string("require_mode") {
            "n" => out.line("require_ht", 1),
            "ac" => out.line("require_vht", 1),
            "ax" => out.line("require_he", 1),
            _ => {}
        }
    }
    let empty = Caps::default();
    capabilities(
        d,
        &mut out,
        &mut c,
        phy.bands.get(&d.band).unwrap_or(&empty),
    );
    if d.band != Band::Ghz6 {
        out.keys(&c, "reg_power_type");
    }
    for line in c.strings("hostapd_options") {
        out.raw(line);
    }
    if c.enabled("num_global_macaddr") {
        out.line("\n#num_global_macaddr", c.number("num_global_macaddr"));
    }
    if c.enabled("macaddr_base") {
        out.line("\n#macaddr_base", c.string("macaddr_base"));
    }
    Ok(out)
}

fn rates(d: &Device, out: &mut Lines) {
    let c = &d.fields;
    let density = c.number("cell_density");
    let legacy = c.enabled("legacy_rates");
    let default = match (d.band.mode(), density, legacy) {
        ("g", 0 | 1, false) | ("a", 1, _) => Some(("60 90 120 180 240 360 480 540", "60 120 240")),
        ("g", 1, true) => Some(("55 60 90 110 120 180 240 360 480 540", "55 110")),
        ("g", 2, false) | ("a", 2, _) => Some(("120 180 240 360 480 540", "120 240")),
        ("g", 2 | 4.., true) => Some(("110 120 180 240 360 480 540", "110")),
        ("g", 3.., _) | ("a", 3, _) => Some(("240 360 480 540", "240")),
        _ => None,
    };
    out.keys(c, "beacon_rate");
    for (name, fallback) in [
        ("supported_rates", default.map(|p| p.0)),
        ("basic_rates", default.map(|p| p.1)),
    ] {
        if c.has(name) {
            let list = c
                .list(name)
                .iter()
                .filter_map(|v| match v {
                    Json::Int(n) => Some((n / 100).to_string()),
                    Json::Float(n) => Some((n / 100.0).to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            out.line(name, list);
        } else if let Some(text) = fallback {
            out.line(name, text);
        }
    }
}

/// Return the capability bits actually advertised. Dependent properties
/// must follow those bits, not the radio's unfiltered hardware bitmap.
fn flags(bits: u32, c: &Fields, options: &[(u32, &str, &str)], out: &mut String) -> u32 {
    let mut advertised = 0;
    for &(bit, key, label) in options {
        if bits & bit != 0 && c.enabled(key) {
            out.push_str(label);
            advertised |= bit;
        }
    }
    advertised
}

fn ht(d: &Device, c: &Fields, caps: &Caps, out: &mut Lines) {
    let mode = c.string("htmode");
    if d.band == Band::Ghz6 || matches!(mode, "" | "NOHT" | "EHT320") {
        return;
    }
    let mut text = if mode.ends_with("20") {
        String::new()
    } else {
        let plus = if d.channel == 0 {
            true
        } else if d.band.mode() == "a" {
            (d.channel / 4) % 2 == 1
        } else {
            match mode {
                "HT40+" => true,
                "HT40-" => false,
                _ => d.channel < 7,
            }
        };
        if plus {
            "[HT40+]".into()
        } else {
            "[HT40-]".into()
        }
    };
    flags(
        caps.ht.into(),
        c,
        &[
            (1, "ldpc", "[LDPC]"),
            (0x10, "greenfield", "[GF]"),
            (0x20, "short_gi_20", "[SHORT-GI-20]"),
            (0x40, "short_gi_40", "[SHORT-GI-40]"),
            (0x80, "tx_stbc", "[TX-STBC]"),
            (0x800, "max_amsdu", "[MAX-AMSDU-7935]"),
            (0x1000, "dsss_cck_40", "[DSSS_CCK-40]"),
        ],
        &mut text,
    );
    let stbc = c.number("rx_stbc").clamp(0, ((caps.ht >> 8) & 3).into()) as usize;
    text.push_str(["", "[RX-STBC1]", "[RX-STBC12]", "[RX-STBC123]"][stbc]);
    out.line("ieee80211n", 1);
    out.keys(c, "ht_coex");
    out.line("ht_capab", text);
}

fn vht(c: &Fields, bits: u32, wide: bool) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let advertised = flags(
        if wide { bits } else { bits & !0x40 },
        c,
        &[
            (0x10, "rxldpc", "[RXLDPC]"),
            (0x20, "short_gi_80", "[SHORT-GI-80]"),
            (0x40, "short_gi_160", "[SHORT-GI-160]"),
            (0x80, "tx_stbc_2by1", "[TX-STBC-2BY1]"),
            (0x800, "su_beamformer", "[SU-BEAMFORMER]"),
            (0x1000, "su_beamformee", "[SU-BEAMFORMEE]"),
            (0x80000, "mu_beamformer", "[MU-BEAMFORMER]"),
            (0x100000, "mu_beamformee", "[MU-BEAMFORMEE]"),
            (0x200000, "vht_txop_ps", "[VHT-TXOP-PS]"),
            (0x400000, "htc_vht", "[HTC-VHT]"),
            (0x10000000, "rx_antenna_pattern", "[RX-ANTENNA-PATTERN]"),
            (0x20000000, "tx_antenna_pattern", "[TX-ANTENNA-PATTERN]"),
        ],
        &mut text,
    );
    let stbc = c.number("rx_stbc").clamp(0, ((bits >> 8) & 7).into()) as usize;
    if let Some(flag) = [
        "",
        "[RX-STBC-1]",
        "[RX-STBC-12]",
        "[RX-STBC-123]",
        "[RX-STBC-1234]",
    ]
    .get(stbc)
    {
        text.push_str(flag);
    }
    for (bit, shift, key, name) in [
        (0x800, 16, "beamformer_antennas", "SOUNDING-DIMENSION"),
        (0x1000, 13, "beamformee_antennas", "BF-ANTENNA"),
    ] {
        if advertised & bit != 0 {
            let count = c.number(key).min(i64::from(((bits >> shift) & 3) + 1));
            let _ = write!(text, "[{name}-{count}]");
        }
    }
    if wide && bits & 12 == 8 && c.number("vht160") >= 2 {
        text.push_str("[VHT160-80PLUS80]");
    } else if wide && matches!(bits & 12, 4 | 8) && c.number("vht160") >= 1 {
        text.push_str("[VHT160]");
    }
    if bits & 3 > 1 && c.number("vht_max_mpdu") >= 11454 {
        text.push_str("[MAX-MPDU-11454]");
    } else if bits & 3 != 0 && c.number("vht_max_mpdu") >= 7991 {
        text.push_str("[MAX-MPDU-7991]");
    }
    let exp = c
        .number("vht_max_a_mpdu_len_exp")
        .min(((bits >> 23) & 7).into());
    if exp > 0 {
        let _ = write!(text, "[MAX-A-MPDU-LEN-EXP{exp}]");
    }
    if bits & 0xc000000 >= 0xc000000 && c.number("vht_link_adapt") > 3 {
        text.push_str("[VHT-LINK-ADAPT-3]");
    }
    if bits & 0xc000000 >= 0x8000000 && c.number("vht_link_adapt") > 2 {
        text.push_str("[VHT-LINK-ADAPT-2]");
    }
    text
}

#[derive(Debug, PartialEq, Eq)]
struct Channel {
    width: i64,
    center: i64,
    he_width: i64,
    he_center: i64,
    class: Option<i64>,
}

impl Channel {
    fn write_he(&self, band: Band, cfg: &Fields, out: &mut Lines) {
        // Independent string options: "0" is explicit, "" is not. On
        // 6 GHz EHT320 the HE half follows the primary even with overrides.
        for (key, value) in [
            ("he_oper_chwidth", self.he_width),
            ("he_oper_centr_freq_seg0_idx", self.he_center),
        ] {
            if self.width == 7 || (band.mode() == "a" && !cfg.enabled(key)) {
                out.line(key, value);
            } else {
                out.keys(cfg, key);
            }
        }
    }
}

fn channel_layout(mode: &str, ch: u16, six: bool) -> Channel {
    let ch = i64::from(ch);
    let block = ch / 4 + i64::from(six);
    let (width, center) = match mode {
        "VHT40" | "HE40" | "EHT40" => (0, ch + if block % 2 == 1 { 2 } else { -2 }),
        "VHT80" | "HE80" | "EHT80" => (1, ch + [-6, 6, 2, -2][(block % 4) as usize]),
        "VHT160" | "HE160" | "EHT160" => {
            let ends: &[i64] = if six {
                &[29, 61, 93, 125, 157, 189, 221]
            } else {
                &[64, 128, 177]
            };
            (
                2,
                ends.iter()
                    .find(|&&end| (end - 28..=end).contains(&ch))
                    .map_or(0, |end| end - 14),
            )
        }
        "EHT320" if six => (
            7,
            [61, 125, 189, 221]
                .into_iter()
                .find(|&end| ch <= end)
                .map_or(0, |end| end - 30),
        ),
        _ => (0, 0),
    };
    let class = if !six {
        None
    } else {
        match mode {
            "HE20" | "EHT20" => Some(131),
            "EHT320" => Some(137),
            "HE40" | "HE80" | "HE160" | "EHT40" | "EHT80" | "EHT160" => Some(132 + width),
            _ => None,
        }
    };
    let (he_width, he_center) = if width == 7 {
        (3, center + if ch < center { -16 } else { 16 })
    } else {
        (width, center)
    };
    Channel {
        width,
        center,
        he_width,
        he_center,
        class,
    }
}

fn capabilities(d: &Device, out: &mut Lines, c: &mut Fields, caps: &Caps) {
    ht(d, c, caps, out);
    let mode = c.string("htmode").to_owned();
    let six = d.band == Band::Ghz6;
    let layout = channel_layout(&mode, d.channel, six);
    if let Some(class) = layout.class {
        out.line("op_class", class);
    }
    let he = mode.starts_with("HE") || mode.starts_with("EHT");
    if d.band == Band::Ghz5 && (he || mode.starts_with("VHT")) && mode != "EHT320" {
        c.default_str("tx_queue_data2_burst", "2.0");
        out.line("ieee80211ac", 1);
        out.line("vht_oper_chwidth", layout.width);
        out.line("vht_oper_centr_freq_seg0_idx", layout.center);
        out.line("vht_capab", vht(c, caps.vht, layout.width >= 2));
    }
    if he {
        if six {
            c.flag("stationary_ap", true);
            out.keys(c, "he_6ghz_reg_pwr_type");
        }
        if c.enabled("he_bss_color_enabled") {
            let control = c.number("he_spr_sr_control")
                | (i64::from(c.enabled("he_spr_non_srg_obss_pd_max_offset")) << 2)
                | i64::from(!c.enabled("he_spr_psr_enabled"));
            c.int("he_spr_sr_control", control);
            out.keys(
                c,
                "he_bss_color he_spr_non_srg_obss_pd_max_offset he_spr_sr_control",
            );
        }
        for (key, bits, mask) in [
            ("he_su_beamformer", caps.ap_he_phy[3], 128),
            ("he_su_beamformee", caps.ap_he_phy[4], 1),
            ("he_mu_beamformer", caps.ap_he_phy[4], 2),
            ("he_twt_required", caps.ap_he_mac, 1),
        ] {
            if bits & mask == 0 {
                c.flag(key, false);
            }
        }
        out.line("ieee80211ax", 1);
        layout.write_he(d.band, c, out);
        out.keys(c,"he_su_beamformer he_su_beamformee he_mu_beamformer he_twt_required
          he_default_pe_duration he_rts_threshold he_mu_edca_qos_info_param_count
          he_mu_edca_qos_info_q_ack he_mu_edca_qos_info_queue_request he_mu_edca_qos_info_txop_request
          he_mu_edca_ac_be_aifsn he_mu_edca_ac_be_aci he_mu_edca_ac_be_ecwmin he_mu_edca_ac_be_ecwmax he_mu_edca_ac_be_timer
          he_mu_edca_ac_bk_aifsn he_mu_edca_ac_bk_aci he_mu_edca_ac_bk_ecwmin he_mu_edca_ac_bk_ecwmax he_mu_edca_ac_bk_timer
          he_mu_edca_ac_vi_ecwmin he_mu_edca_ac_vi_ecwmax he_mu_edca_ac_vi_aifsn he_mu_edca_ac_vi_aci he_mu_edca_ac_vi_timer
          he_mu_edca_ac_vo_aifsn he_mu_edca_ac_vo_aci he_mu_edca_ac_vo_ecwmin he_mu_edca_ac_vo_ecwmax he_mu_edca_ac_vo_timer");
        if mode.starts_with("EHT") {
            out.line("ieee80211be", 1);
            if d.band.mode() == "a" {
                out.line("eht_oper_chwidth", layout.width);
                out.line("eht_oper_centr_freq_seg0_idx", layout.center);
            }
        }
    }
    out.keys(c, "tx_queue_data2_burst stationary_ap");
    if he {
        out.keys(c, "mbssid");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vht_beamforming_dimensions_require_the_advertised_role() {
        // Test the independent policy bits, hardware support, two fields
        // encoded as N-1 and narrower user limits in all combinations.
        for hardware in 0..4 {
            for policy in 0..4 {
                for dimensions in 0..16 {
                    for limit in 1..=4 {
                        let mut opts = Fields::default();
                        opts.flag("su_beamformer", policy & 1 != 0);
                        opts.flag("su_beamformee", policy & 2 != 0);
                        opts.int("beamformer_antennas", limit);
                        opts.int("beamformee_antennas", 5 - limit);
                        let tx = dimensions & 3;
                        let rx = dimensions >> 2;
                        let bits = (hardware << 11) | (tx << 16) | (rx << 13);
                        let text = vht(&opts, bits, true);
                        for (bit, role, count, value) in [
                            (
                                1,
                                "SU-BEAMFORMER",
                                "SOUNDING-DIMENSION",
                                (tx + 1).min(limit as u32),
                            ),
                            (
                                2,
                                "SU-BEAMFORMEE",
                                "BF-ANTENNA",
                                (rx + 1).min((5 - limit) as u32),
                            ),
                        ] {
                            let expected = hardware & policy & bit != 0;
                            assert_eq!(text.contains(&format!("[{role}]")), expected);
                            assert_eq!(text.contains(&format!("[{count}-")), expected);
                            if expected {
                                assert!(text.contains(&format!("[{count}-{value}]")));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn he_overrides_are_independent_except_the_320mhz_compatibility_half() {
        let render = |band, mode, ch, opts: &Fields| {
            let mut out = Lines::default();
            channel_layout(mode, ch, band == Band::Ghz6).write_he(band, opts, &mut out);
            out.finish()
        };
        let mut opts = Fields::default();
        assert_eq!(render(Band::Ghz2, "HE20", 6, &opts), "");
        opts.set("he_oper_chwidth", "0");
        assert_eq!(render(Band::Ghz2, "HE20", 6, &opts), "he_oper_chwidth=0\n");
        assert_eq!(
            render(Band::Ghz5, "HE80", 36, &opts),
            "he_oper_chwidth=0\nhe_oper_centr_freq_seg0_idx=42\n"
        );
        opts.set("he_oper_chwidth", "");
        opts.set("he_oper_centr_freq_seg0_idx", "50");
        assert_eq!(
            render(Band::Ghz5, "HE80", 36, &opts),
            "he_oper_chwidth=1\nhe_oper_centr_freq_seg0_idx=50\n"
        );
        opts.set("he_oper_chwidth", "2");
        assert_eq!(
            render(Band::Ghz6, "EHT320", 37, &opts),
            "he_oper_chwidth=3\nhe_oper_centr_freq_seg0_idx=47\n"
        );
    }

    #[test]
    fn primary_channel_selects_the_correct_he_half_of_eht320() {
        for n in 0..=u16::MAX {
            let layout = channel_layout("EHT320", n, true);
            if n <= 221 {
                assert!(matches!(layout.center, 31 | 95 | 159 | 191));
                assert_eq!((layout.he_center - layout.center).abs(), 16);
                assert_eq!(
                    layout.he_center < layout.center,
                    i64::from(n) < layout.center
                );
            } else {
                assert_eq!(layout.center, 0);
            }
        }
    }
}
