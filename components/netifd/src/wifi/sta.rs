//! Supplicant and the non-wpad interface contract. The supplicant's
//! daemon still owns association, roaming and the deferred configuration.
use super::{
    auth::{Auth, Security},
    invalid,
    model::{Address, Device, Interface, Lines, Mode},
    phy::{Band, Wiphy},
    schema::Fields,
    Result,
};
use owrt_ubus::json::Json;

pub(super) fn path(v: &Interface) -> String {
    format!("/var/run/wpa-supplicant-{}.conf", v.name)
}

pub(super) const CA_BUNDLE: &str = "/etc/ssl/certs/ca-certificates.crt";
const MESH:&str="mesh_retry_timeout mesh_confirm_timeout mesh_holding_timeout mesh_max_peer_links
    mesh_max_retries mesh_ttl mesh_element_ttl mesh_hwmp_max_preq_retries mesh_path_refresh_time
    mesh_min_discovery_timeout mesh_hwmp_active_path_timeout mesh_hwmp_preq_min_interval
    mesh_hwmp_net_diameter_traversal_time mesh_hwmp_rootmode mesh_hwmp_rann_interval mesh_gate_announcements
    mesh_sync_offset_max_neighor mesh_rssi_threshold mesh_hwmp_active_path_to_root_timeout mesh_hwmp_root_interval
    mesh_hwmp_confirmation_interval mesh_awake_window mesh_plink_timeout mesh_auto_open_plinks mesh_fwding
    mesh_nolearn mesh_power_mode";

fn mesh_fields(target: &mut Vec<(String, Json)>, c: &Fields) {
    for k in MESH.split_ascii_whitespace() {
        if let Some(v) = c.get(k) {
            target.push((k.into(), v.clone()));
        }
    }
}

fn fixed(d: &Device, c: &mut Fields) {
    let Some(freq) = d.freq() else {
        return;
    };
    if d.release7 {
        c.default_int("noscan", 1);
    }
    c.default_int("fixed_freq", 1);
    c.default_int("frequency", freq.into());
    let mode = d.fields.string("htmode");
    match mode {
        "VHT80" | "HE80" | "EHT80" => c.default_int("max_oper_chwidth", 1),
        "VHT160" | "HE160" | "EHT160" => c.default_int("max_oper_chwidth", 2),
        "EHT320" => c.default_int("max_oper_chwidth", 9),
        "VHT20" | "VHT40" | "HE20" | "HE40" | "EHT20" | "EHT40" => {
            c.default_int("max_oper_chwidth", 0)
        }
        _ => c.default_int("disable_vht", 1),
    }
    match mode {
        "NOHT" => c.default_int("disable_ht", 1),
        "HT20" | "VHT20" | "HE20" | "EHT20" => c.default_int("disable_ht40", 1),
        _ if c.has("max_oper_chwidth") => c.default_int("ht40", 1),
        _ => {}
    }
    if mode.starts_with("VHT") {
        c.default_int("vht", 1);
    }
}

fn rate(n: i64) -> String {
    let tail = (n / 100) % 10;
    if tail > 0 {
        format!("{}.{tail}", n / 1000)
    } else {
        (n / 1000).to_string()
    }
}
fn rates(c: &Fields, mesh: bool) -> Option<String> {
    let list = c
        .list("basic_rate")
        .iter()
        .filter_map(|v| match v {
            Json::Int(n) => Some(*n),
            Json::Str(s) => s.parse::<i64>().ok(),
            _ => None,
        })
        .map(|r| if mesh { (r / 100).to_string() } else { rate(r) })
        .collect::<Vec<_>>();
    (!list.is_empty()).then(|| list.join(if mesh { " " } else { "," }))
}

fn enterprise(c: &mut Fields, ca: bool) {
    if !c.has("erp") {
        c.copy("erp", "fils");
    }
    if ca && c.enabled("ca_cert_usesystem") {
        c.set("ca_cert", CA_BUNDLE);
    }
    let method = c.string("eap_type").to_owned();
    if matches!(method.as_str(), "fast" | "peap" | "ttls" | "tls") {
        c.set("eap", method.to_ascii_uppercase());
    }
    if matches!(method.as_str(), "fast" | "peap" | "ttls") {
        let auth = c.text("auth").unwrap_or("MSCHAPV2");
        let (prefix, inner) = if auth.starts_with("auth") {
            ("", auth)
        } else if let Some(inner) = auth.strip_prefix("EAP-") {
            (
                if method == "ttls" {
                    "autheap="
                } else {
                    "auth="
                },
                inner,
            )
        } else {
            ("auth=", auth)
        };
        let nested_tls = auth == "EAP-TLS";
        c.set("phase2", format!("\"{prefix}{inner}\""));
        if nested_tls && ca && c.enabled("ca_cert2_usesystem") {
            c.set("ca_cert2", CA_BUNDLE);
        }
    }
}

fn network(d: &Device, v: &Interface, c: &mut Fields, ca: bool) -> Result<Lines> {
    let mut out = Lines::default();
    let security = Security::from_config(d, c, false, false)?;
    use Auth::*;
    match security.auth {
        Sae | Owe | Eap2 | Eap192 => c.int("ieee80211w", 2),
        Transition if !c.enabled("ieee80211w") => c.int("ieee80211w", 1),
        _ => {}
    }
    let ht = d.fields.string("htmode");
    c.flag(
        "rsn_overriding",
        (ht.starts_with("EHT") || ht.starts_with("HE")) && c.enabled("rsn_override"),
    );
    c.default_int("ieee80211r", 0);
    c.default_int("sae_pwe", 2);
    c.default_int("multi_ap", 0);
    c.int("scan_ssid", 1);
    match v.mode {
        Mode::Sta => c.default_int("multi_ap_backhaul_sta", c.number("multi_ap")),
        Mode::Adhoc => {
            c.int("scan_ssid", 0);
            out.line("mode", 1);
            fixed(d, c);
        }
        Mode::Mesh => {
            c.remove("ssid");
            c.copy("ssid", "mesh_id");
            c.remove("scan_ssid");
            out.line("mode", 5);
            fixed(d, c);
            if security.auth != Open {
                c.set("key_mgmt", "SAE");
            }
            c.remove("ieee80211w");
        }
        _ => return Err(invalid()),
    }
    if v.mode != Mode::Mesh {
        match security.wpa {
            1 => c.set("proto", "WPA"),
            2 => c.set("proto", "RSN"),
            _ => {}
        }
    }
    match security.auth {
        Open => {}
        Wps => c.set("key_mgmt", "WPS"),
        Compat | MixedEap => return Err(invalid()),
        auth => {
            if v.mode != Mode::Mesh || !matches!(auth, Psk | Sae | Transition) {
                security.management(c, false);
                c.copy("key_mgmt", "wpa_key_mgmt");
            }
            if matches!(auth, Psk | Sae | Transition) {
                let field = if v.mode == Mode::Mesh || auth == Sae {
                    "sae_password"
                } else {
                    "psk"
                };
                c.set(field, format!("\"{}\"", c.string("key")));
            }
            if matches!(auth, Enterprise | Eap2 | Eap192) {
                enterprise(c, ca);
            }
        }
    }
    if security.pairwise == Some("GCMP") {
        c.set("pairwise", "GCMP");
        c.set("group", "GCMP");
    }
    c.default_str("key_mgmt", "NONE");
    if let Some(r) = rates(c, v.mode == Mode::Mesh) {
        c.set(
            if v.mode == Mode::Mesh {
                "mesh_basic_rates"
            } else {
                "rates"
            },
            r,
        );
    }
    if c.has("mcast_rate") {
        c.set("mcast_rate", rate(c.number("mcast_rate")));
    }
    for k in [
        "altsubject_match",
        "altsubject_match2",
        "domain_match",
        "domain_match2",
        "domain_suffix_match",
        "domain_suffix_match2",
    ] {
        if matches!(c.get(k), Some(Json::Array(_))) {
            if c.list(k).is_empty() {
                c.remove(k);
            } else {
                c.set(k, c.join(k, ";"));
            }
        }
    }
    for k in "ssid identity anonymous_identity password ca_cert ca_cert2 client_cert client_cert2
        subject_match subject_match2 altsubject_match altsubject_match2 domain_match domain_match2
        domain_suffix_match domain_suffix_match2 private_key private_key_passwd private_key2 private_key2_passwd"
        .split_ascii_whitespace(){
        if let Some(s)=c.text(k){out.quoted(k,s);}
    }
    out.keys(c,"rsn_overriding scan_ssid noscan disabled multi_ap_profile multi_ap_backhaul_sta
        ocv beacon_prot key_mgmt sae_pwe psk sae_password pairwise group bssid
        proto mesh_fwding mesh_rssi_threshold frequency fixed_freq disable_ht disable_ht40 disable_vht vht max_oper_chwidth
        ht40 beacon_int ieee80211w rates mesh_basic_rates mcast_rate bssid_blacklist bssid_whitelist erp eap phase2");
    Ok(out)
}

pub(super) fn render(d: &Device, v: &Interface, phy: &Wiphy, ca: bool) -> Result<(String, Json)> {
    let mut c = v.fields.clone();
    if v.bridge.is_some()
        && (v.mode == Mode::Adhoc
            || (v.mode == Mode::Sta && !c.enabled("wds") && !c.enabled("multi_ap")))
    {
        return Err(invalid());
    }
    if let Some(country) = d.fields.text("country_code") {
        c.set("country", country);
    } else {
        c.remove("country");
    }
    c.int("beacon_int", d.fields.number("beacon_int"));
    let freq_list = if let Some(list) = d.fields.get("scan_list") {
        list.clone()
    } else {
        let radio = phy
            .radios
            .iter()
            .find(|r| i64::from(r.index) == i64::from(d.target.radio));
        let freqs = phy
            .bands
            .get(&d.band)
            .into_iter()
            .flat_map(|b| b.frequencies.iter())
            .filter(|(freq, disabled)| !*disabled && radio.is_none_or(|r| r.contains(*freq)))
            .map(|(freq, _)| Json::Int((*freq).into()))
            .collect::<Vec<_>>();
        if freqs.is_empty() {
            Json::Null
        } else {
            Json::Array(freqs)
        }
    };
    c.put("freq_list", freq_list.clone());
    let mut file = Lines::default();
    file.keys(&c, "country beacon_int freq_list");
    let net = network(d, v, &mut c, ca)?.finish();
    file.raw("network={");
    for line in net.lines() {
        file.raw(&format!("\t{line}"));
    }
    file.raw("}");
    let mut entry = vec![
        ("mode".into(), Json::Str(v.mode.label().into())),
        ("ctrl".into(), Json::Str("/var/run/wpa_supplicant".into())),
        ("iface".into(), Json::Str(v.name.clone())),
        ("config".into(), Json::Str(path(v))),
        ("4addr".into(), Json::Bool(c.enabled("wds"))),
        ("mlo".into(), Json::Bool(c.enabled("mlo"))),
        ("freq_list".into(), freq_list),
        ("powersave".into(), Json::Bool(false)),
    ];
    if v.address != Address::Default {
        entry.push(("macaddr".into(), Json::Str(c.string("macaddr").into())));
    }
    if c.enabled("wds") {
        entry.push((
            "bridge".into(),
            v.bridge.clone().map_or(Json::Null, Json::Str),
        ));
    }
    if v.mode == Mode::Mesh {
        mesh_fields(&mut entry, &v.fields);
    }
    Ok((file.finish(), Json::Object(entry)))
}

fn iw_mode(d: &Device) -> Option<&'static str> {
    Some(match d.fields.string("htmode") {
        "HT20" | "VHT20" | "HE20" | "EHT20" => "HT20",
        "VHT80" | "HE80" | "EHT80" | "HE160" | "EHT160" | "EHT320" => "80MHZ",
        "" | "NOHT" => "NOHT",
        "VHT40+" | "EHT40+" => "HT40+",
        "VHT40-" | "EHT40-" => "HT40-",
        mode @ ("HT40" | "HE40" | "VHT40" | "EHT40")
            if d.release7 || matches!(mode, "HT40" | "HE40") =>
        {
            if (d.band == Band::Ghz2 && d.channel < 7)
                || (d.band != Band::Ghz2 && (d.channel / 4) % 2 == 1)
            {
                "HT40+"
            } else {
                "HT40-"
            }
        }
        _ => return None,
    })
}

pub(super) fn wdev(v: &Interface, d: &Device) -> Result<super::wdev::Entry> {
    let c = &v.fields;
    // iw's unprotected join is never an encryption fallback.
    if v.mode != Mode::Monitor && !matches!(c.string("encryption"), "" | "none") {
        return Err(invalid());
    }
    let ssid = if v.mode == Mode::Mesh {
        c.get("mesh_id").or_else(|| c.get("ssid"))
    } else {
        c.get("ssid")
    };
    let mut entry = vec![
        ("mode".into(), Json::Str(v.mode.label().into())),
        ("ssid".into(), ssid.cloned().unwrap_or(Json::Null)),
    ];
    if v.address != Address::Default {
        entry.push((
            "macaddr".into(),
            c.get("macaddr").cloned().unwrap_or(Json::Null),
        ));
    }
    if let Some(freq) = d.freq() {
        entry.push(("freq".into(), Json::Int(freq.into())));
    }
    if let Some(mode) = iw_mode(d) {
        entry.push(("htmode".into(), Json::Str(mode.into())));
    }
    if v.mode != Mode::Monitor {
        if let Some(rates) = rates(c, false) {
            entry.push(("basic-rates".into(), Json::Str(rates)));
        }
        if c.has("mcast_rate") {
            entry.push(("mcast-rate".into(), Json::Str(rate(c.number("mcast_rate")))));
        }
        entry.push((
            "beacon-interval".into(),
            Json::Int(d.fields.number("beacon_int")),
        ));
        if v.mode == Mode::Adhoc {
            if let Some(bssid) = c.get("bssid") {
                entry.push(("bssid".into(), bssid.clone()));
            }
        }
        if v.mode == Mode::Mesh {
            mesh_fields(&mut entry, c);
        }
    }
    super::wdev::Entry::new(&v.name, v.mode, entry)
}
