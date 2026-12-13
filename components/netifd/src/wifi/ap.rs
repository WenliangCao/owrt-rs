//! AP/BSS generation: wpad owns reconciliation. The PSK, SAE, VLAN and MAC
//! files are part of the same plan as the corresponding text configuration.
use super::{
    auth::{Auth, Security},
    invalid,
    model::{Address, Device, Interface, Lines, Plan},
    phy::{Band, Wiphy},
    read,
    schema::{hash, Fields},
    Result,
};
use owrt_ubus::json::Json;
use std::fmt::Write as _;
use std::path::Path;

pub(super) fn bss(
    out: &mut Lines,
    d: &Device,
    v: &Interface,
    phy: &Wiphy,
    disabled: bool,
    plan: &mut Plan,
) -> Result<()> {
    for peer in std::iter::once(None).chain(v.transition.as_deref().map(Some)) {
        let mut c = v.fields.clone();
        let name = peer.unwrap_or(&v.name);
        if let Some(other) = &v.transition {
            let owe = format!("{}OWE", c.string("ssid"));
            c.flag("ignore_broadcast_ssid", peer.is_none());
            if peer.is_some() {
                c.set("owe_transition_ssid", owe);
                c.set("owe_transition_ifname", &v.name);
                c.set("encryption", "none");
            } else {
                c.set("ssid", owe);
                c.set("owe_transition_ifname", other);
            }
        }
        out.raw(&format!("\n# Setup interface: {name}"));
        out.line(
            if plan.ap || peer.is_some() {
                "bss"
            } else {
                "interface"
            },
            name,
        );
        setup(out, v, &mut c, disabled);
        let security = Security::from_config(d, &c, true, phy.gcmp256)?;
        let six = d.band == Band::Ghz6;
        station_files(v, name, &mut c, &security, six, plan)?;
        let mut vlan_possible = authentication(out, &mut c, &security, six)?;
        accounting(out, &c);
        if !matches!(
            security.auth,
            Auth::Enterprise | Auth::Eap2 | Auth::MixedEap | Auth::Eap192
        ) && c.enabled("auth_server_addr")
        {
            radius(out, &c);
            out.line("macaddr_acl", 2);
        }
        wps(out, &mut c, security.auth)?;
        for name in ["rrm_neighbor_report", "rrm_beacon_report"] {
            if !c.has(name) {
                c.copy(name, "ieee80211k");
            }
        }
        out.keys(
            &c,
            "rrm_neighbor_report rrm_beacon_report rnr ftm_responder",
        );
        if c.enabled("ftm_responder") {
            out.keys(&c, "ftm_responder lci civic");
        }
        if c.enabled("macfilter") {
            let path = format!("/var/run/hostapd-{name}.maclist");
            let allow = c.string("macfilter") == "allow";
            vlan_possible |= allow;
            out.line(
                if allow {
                    "accept_mac_file"
                } else {
                    "deny_mac_file"
                },
                &path,
            );
            out.line("macaddr_acl", i32::from(allow));
            let mut list = c.join("maclist", "\n");
            if let Some(file) = c.text("macfile").filter(|p| !p.is_empty()) {
                if let Ok(extra) = read(Path::new(file)) {
                    list.push_str(&extra);
                }
            }
            plan.file(path, list, false)?;
        }
        vlans(out, v, name, &mut c, vlan_possible, plan)?;
        if c.enabled("eap_server") {
            c.default_int("eap_server_erp", 1);
            out.keys(&c,"eap_server eap_server_erp eap_user_file ca_cert server_cert private_key private_key_passwd server_id");
        }
        roaming(out, &mut c, &security)?;
        management(out, &mut c, &security, six);
        for raw in c.strings("hostapd_bss_options") {
            out.raw(raw);
        }
        if c.enabled("mlo") {
            out.raw("mld_ap=1");
            out.line("mld_link_id", d.target.radio);
        }
        match v.address {
            Address::Default => out.raw("#default_macaddr"),
            Address::Random => out.raw("#random_macaddr"),
            Address::Explicit => {}
        }
    }
    Ok(())
}

fn setup(out: &mut Lines, v: &Interface, c: &mut Fields, disabled: bool) {
    if let Some(bridge) = &v.bridge {
        c.set("bridge", bridge);
    }
    if let Some(name) = &v.bridge_ifname {
        c.set("snoop_iface", name);
    }
    if c.enabled("wds") {
        c.flag("wds_sta", true);
    } else {
        c.remove("wds_bridge");
    }
    if c.enabled("multicast_to_unicast") || c.enabled("proxy_arp") {
        c.int("ap_isolate", 1);
    }
    if c.enabled("proxy_arp") {
        c.default_int("na_mcast_to_ucast", 1);
    }
    out.line("bssid", c.string("macaddr"));
    if let Some(ssid) = c.text("ssid") {
        out.quoted("ssid2", ssid);
    }
    c.set("ctrl_interface", "/var/run/hostapd");
    c.int("wmm_enabled", 1);
    if disabled {
        c.int("start_disabled", 1);
    } else {
        c.remove("start_disabled");
    }
    out.keys(
        c,
        "ctrl_interface ap_isolate max_num_sta ap_max_inactivity airtime_bss_weight
        airtime_bss_limit airtime_sta_weight bss_load_update_period chan_util_avg_period
        disassoc_low_ack skip_inactivity_poll ignore_broadcast_ssid uapsd_advertisement_enabled
        utf8_ssid multi_ap multi_ap_vlanid multi_ap_profile tdls_prohibit bridge
        wds_sta wds_bridge snoop_iface vendor_elements nas_identifier radius_acct_interim_interval
        ocv spp_amsdu multicast_to_unicast preamble proxy_arp per_sta_vif mbo
        bss_transition wnm_sleep_mode wnm_sleep_mode_no_keys qos_map_set max_listen_int
        dtim_period wmm_enabled start_disabled na_mcast_to_ucast no_probe_resp_if_max_sta",
    );
}

fn station_files(
    v: &Interface,
    name: &str,
    c: &mut Fields,
    sec: &Security,
    six: bool,
    plan: &mut Plan,
) -> Result<()> {
    use Auth::*;
    for (enabled, key, ext) in [
        (
            !six && matches!(sec.auth, Psk | Transition | Compat),
            "wpa_psk_file",
            "psk",
        ),
        (
            matches!(sec.auth, Sae | Transition | Compat),
            "sae_password_file",
            "sae",
        ),
    ] {
        if !enabled {
            continue;
        }
        let path = format!("/var/run/hostapd-{name}.{ext}");
        let mut body = String::new();
        for station in &v.stations {
            let key = station.string("key");
            if key.is_empty() {
                continue;
            }
            let vid = station.string("vid");
            for mac in station.strings("mac") {
                if ext == "psk" {
                    if !vid.is_empty() {
                        let _ = write!(body, "vlanid={vid} ");
                    }
                    let _ = writeln!(body, "{mac} {key}");
                } else {
                    let addr = if mac == "00:00:00:00:00:00" {
                        "ff:ff:ff:ff:ff:ff"
                    } else {
                        mac
                    };
                    let _ = write!(body, "{key}|mac={addr}");
                    if !vid.is_empty() {
                        let _ = write!(body, "|vlanid={vid}");
                    }
                    body.push('\n');
                }
                if body.len() > super::FILE_LIMIT {
                    return Err(invalid());
                }
            }
        }
        c.default_str(key, &path);
        plan.file(path, body, false)?;
    }
    Ok(())
}

fn vlans(
    out: &mut Lines,
    v: &Interface,
    name: &str,
    c: &mut Fields,
    possible: bool,
    plan: &mut Plan,
) -> Result<()> {
    let path = format!("/var/run/hostapd-{name}.vlan");
    let mut body = String::new();
    for (section, vlan) in &v.vlans {
        if vlan.enabled("name") && vlan.enabled("vid") {
            let port = format!("{name}-{}", vlan.string("name"));
            if !super::token(&port) || port.len() > 15 {
                return Err(invalid());
            }
            let _ = writeln!(body, "{} {port}", vlan.string("vid"));
            let key = format!("{}/{section}", v.section);
            if let Some((_, ifname)) = plan.ifnames.iter_mut().find(|(k, _)| *k == key) {
                *ifname = port;
            } else {
                plan.ifnames.push((key, port));
            }
        }
    }
    c.default_str("vlan_file", &path);
    plan.file(path, body, false)?;
    out.keys(c, "vlan_file");
    if possible && c.enabled("dynamic_vlan") {
        c.default_int("vlan_no_bridge", i64::from(!c.enabled("vlan_bridge")));
        out.keys(
            c,
            "dynamic_vlan vlan_naming vlan_bridge vlan_no_bridge vlan_tagged_interface",
        );
    }
    Ok(())
}

fn radius(out: &mut Lines, c: &Fields) {
    for server in c.strings("auth_server_addr") {
        out.line("auth_server_addr", server);
        out.keys(c, "auth_server_port auth_server_shared_secret");
    }
    out.keys(c, "radius_auth_req_attr");
}

fn accounting(out: &mut Lines, c: &Fields) {
    for server in c.strings("acct_server_addr") {
        out.line("acct_server_addr", server);
        out.keys(c, "acct_server_port acct_server_shared_secret");
    }
    out.keys(c, "radius_acct_req_attr");
}

fn authentication(out: &mut Lines, c: &mut Fields, s: &Security, six: bool) -> Result<bool> {
    use Auth::*;
    c.int("wpa", s.wpa.into());
    if let Some(cipher) = s.pairwise {
        c.set("wpa_pairwise", cipher);
    }
    match s.auth {
        Sae | Owe | Eap2 | Eap192 => c.int("ieee80211w", 2),
        Transition | MixedEap => c.default_int("ieee80211w", 1),
        Compat => {
            c.default_int("ieee80211w", if six { 2 } else { 0 });
            if !six {
                c.int("rsn_override_mfp", 2);
                c.int("rsn_override_omit_rsnxe", 1);
                c.set("rsn_override_pairwise", "CCMP");
            }
            if s.override_256 {
                c.set("rsn_override_pairwise_2", "GCMP-256");
                c.int("rsn_override_mfp_2", 2);
            }
        }
        _ => {}
    }
    if s.auth == Owe {
        c.default_str("owe_groups", "19 20 21");
        c.default_int("owe_ptk_workaround", 1);
    }
    if matches!(s.auth, Sae | Transition | Compat) {
        c.int("sae_require_mfp", 1);
        c.default_str("sae_groups", "19 20 21");
        if !c.enabled("ppsk") {
            c.default_int("sae_pwe", if six { 1 } else { 2 });
        }
    }
    if c.enabled("own_ip_addr") {
        c.remove("dynamic_own_ip_addr");
    }
    if s.wpa == 0 {
        c.remove("wpa_disable_eapol_key_retries");
    }
    let vlan = match s.auth {
        Wps => return Err(invalid()),
        Open | Owe => {
            c.int("wps_state", 1);
            if let Some(ssid) = c.text("owe_transition_ssid") {
                out.quoted("owe_transition_ssid", ssid);
            }
            out.keys(c, "owe_transition_bssid owe_transition_ifname");
            false
        }
        Psk | Sae | Transition | Compat => {
            if c.enabled("ppsk") {
                radius(out, c);
                c.int("macaddr_acl", 2);
                c.int("wpa_psk_radius", 2);
            } else {
                match c.string("key").len() {
                    0 => {}
                    64 => c.copy("wpa_psk", "key"),
                    8..=63 => c.copy("wpa_passphrase", "key"),
                    _ => return Err(invalid()),
                }
            }
            true
        }
        Enterprise | Eap2 | MixedEap | Eap192 => {
            if c.enabled("fils") {
                if !c.has("erp_domain") {
                    c.copy("erp_domain", "mobility_domain");
                }
                if !c.has("erp_domain") {
                    c.set("erp_domain", &hash(&format!("{}\n", c.string("ssid")))[..8]);
                }
                if !c.has("fils_realm") {
                    c.copy("fils_realm", "erp_domain");
                }
                c.default_int("erp_send_reauth_start", 1);
                if !c.has("fils_cache_id") {
                    c.set(
                        "fils_cache_id",
                        &hash(&format!("{}\n", c.string("fils_realm")))[..4],
                    );
                }
            }
            if !c.enabled("eap_server") {
                radius(out, c);
                accounting(out, c);
            }
            if c.enabled("radius_das_client") && c.enabled("radius_das_secret") {
                c.default_int("radius_das_port", 3799);
                c.set(
                    "radius_das_client",
                    format!(
                        "{} {}",
                        c.string("radius_das_client"),
                        c.string("radius_das_secret")
                    ),
                );
            }
            c.default_int("eapol_version", i64::from(s.wpa & 1));
            if !c.enabled("eapol_version") {
                c.remove("eapol_version");
            }
            out.raw("eapol_key_index_workaround=1");
            out.raw("ieee8021x=1");
            true
        }
    };
    out.keys(c,"sae_require_mfp sae_password_file sae_pwe sae_groups sae_track_password time_advertisement time_zone
        wpa_group_rekey wpa_ptk_rekey wpa_gmk_rekey wpa_strict_rekey macaddr_acl wpa_psk_radius wpa_psk
        wpa_passphrase wpa_psk_file eapol_version dynamic_vlan radius_request_cui eap_reauth_period
        radius_das_client radius_das_port owe_groups owe_ptk_workaround own_ip_addr dynamic_own_ip_addr
        wpa_disable_eapol_key_retries auth_algs wpa wpa_pairwise erp_domain fils_realm erp_send_reauth_start fils_cache_id");
    Ok(vlan)
}

fn wps(out: &mut Lines, c: &mut Fields, auth: Auth) -> Result<()> {
    if c.number("multi_ap") == 1
        || !matches!(
            auth,
            Auth::Open | Auth::Owe | Auth::Psk | Auth::Sae | Auth::Transition | Auth::Compat
        )
    {
        return Ok(());
    }
    let mut methods = Vec::new();
    if c.enabled("wps_pushbutton") {
        methods.push("push_button");
    }
    if c.enabled("wps_label") {
        methods.push("label");
    }
    if methods.is_empty() {
        return Ok(());
    }
    c.set("config_methods", methods.join(" "));
    c.int("eap_server", 1);
    c.default_int("wps_state", 2);
    if c.enabled("ext_registrar") && !c.has("upnp_iface") {
        c.copy("upnp_iface", "bridge");
    }
    if c.enabled("multi_ap") && c.enabled("multi_ap_backhaul_ssid") {
        out.quoted("multi_ap_backhaul_ssid", c.string("multi_ap_backhaul_ssid"));
        let key = c.string("multi_ap_backhaul_key");
        let name = match key.len() {
            64 => "multi_ap_backhaul_wpa_psk",
            9.. => "multi_ap_backhaul_wpa_passphrase",
            _ => return Err(invalid()),
        };
        out.line(name, key);
    }
    out.keys(c,"wps_state device_type device_name config_methods wps_independent eap_server ap_pin ap_setup_locked upnp_iface");
    Ok(())
}

fn roaming(out: &mut Lines, c: &mut Fields, s: &Security) -> Result<()> {
    if !c.enabled("ieee80211r") || s.wpa < 2 {
        return Ok(());
    }
    if !c.has("mobility_domain") {
        c.set(
            "mobility_domain",
            &hash(&format!("{}\n", c.string("ssid")))[..4],
        );
    }
    c.default_int("ft_psk_generate_local", i64::from(s.auth == Auth::Psk));
    if !c.has("ft_iface") {
        c.copy("ft_iface", "snoop_iface");
    }
    if !c.enabled("ft_psk_generate_local") {
        if !c.enabled("r0kh") || !c.enabled("r1kh") {
            let secret = c
                .text("auth_secret")
                .or_else(|| c.text("key"))
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)?;
            let digest = hash(&format!("{}/{secret}", c.string("mobility_domain")));
            for (name, prefix) in [
                ("r0kh", "ff:ff:ff:ff:ff:ff,*"),
                ("r1kh", "00:00:00:00:00:00,00:00:00:00:00:00"),
            ] {
                if !c.has(name) {
                    c.put(
                        name,
                        Json::Array(vec![Json::Str(format!("{prefix},{digest}"))]),
                    );
                }
            }
        }
        for name in ["r0kh", "r1kh"] {
            for val in c.strings(name) {
                out.line(name, val.replacen(',', " ", 2));
            }
        }
        out.keys(c, "r1_key_holder r0_key_lifetime pmk_r1_push");
    }
    out.keys(
        c,
        "mobility_domain ft_psk_generate_local ft_over_ds reassociation_deadline ft_iface",
    );
    Ok(())
}

fn transition(c: &Fields, auth: Auth) -> u8 {
    if c.strings("transition_disable")
        .any(|v| matches!(v, "off" | "0"))
    {
        return 0;
    }
    let mut bits = 0;
    for s in c.strings("transition_disable") {
        bits |= match s {
            "on" | "1" => {
                return match auth {
                    Auth::Sae => 1,
                    Auth::Eap2 | Auth::Eap192 => 4,
                    Auth::Owe if !c.enabled("owe_transition") => 8,
                    _ => 0,
                }
            }
            "sae" => 1,
            "sae-pk" => 2,
            "wpa3" => 4,
            "owe" => 8,
            _ => 0,
        }
    }
    bits
}

fn management(out: &mut Lines, c: &mut Fields, s: &Security, six: bool) {
    if s.wpa < 2
        || !["ieee80211w", "rsn_override_mfp", "rsn_override_mfp_2"]
            .iter()
            .any(|k| c.enabled(k))
    {
        out.line("ieee80211w", 0);
    } else {
        let cipher = c
            .text("ieee80211w_mgmt_cipher")
            .unwrap_or(s.group_cipher())
            .to_string();
        c.set("group_mgmt_cipher", cipher);
        c.default_int("beacon_prot", 1);
        out.keys(c,"ieee80211w group_mgmt_cipher beacon_prot assoc_sa_query_max_timeout assoc_sa_query_retry_timeout");
    }
    if s.wpa >= 2 {
        let bits = transition(c, s.auth);
        if bits != 0 {
            out.line("transition_disable", format_args!("0x{bits:02x}"));
        }
        if c.enabled("bridge") && c.enabled("rsn_preauth") {
            c.default_int("okc", 1);
            c.copy("rsn_preauth_interfaces", "bridge");
            out.keys(c, "rsn_preauth rsn_preauth_interfaces");
        } else {
            c.default_int(
                "okc",
                i64::from(matches!(
                    s.auth,
                    Auth::Sae | Auth::Transition | Auth::Compat | Auth::Owe
                )),
            );
        }
        if !c.enabled("okc") && !c.enabled("fils") {
            c.int("disable_pmksa_caching", 1);
        }
        out.keys(c, "okc disable_pmksa_caching");
    }
    if c.enabled("hs20") {
        out.keys(c,"hs20 disable_dgaf anqp_domain_id hs20_deauth_req_timeout hs20_wan_metrics
        hs20_operating_class hs20_t_c_filename hs20_t_c_timestamp hs20_t_c_server_url hs20_conn_capab");
    }
    if c.enabled("iw_enabled") {
        c.int("interworking", 1);
        // Keep the published 3GPP override of domain_name for compatibility.
        for key in ["domain_name", "anqp_3gpp_cell_net"] {
            if c.enabled(key) {
                c.set("domain_name", c.join(key, ","));
            }
        }
        out.keys(c,"interworking internet asra uesa access_network_type hessid venue_group venue_type network_auth_type
            gas_address3 roaming_consortium anqp_elem nai_realm venue_name venue_url domain_name anqp_3gpp_cell_net");
    }
    s.management(c, six);
    out.keys(c, "wpa_key_mgmt");
    for keys in [
        "rsn_override_key_mgmt rsn_override_pairwise rsn_override_mfp",
        "rsn_override_key_mgmt_2 rsn_override_pairwise_2 rsn_override_mfp_2",
    ] {
        if keys.split_whitespace().all(|k| c.enabled(k)) {
            out.keys(c, keys);
        }
    }
    if c.enabled("rsn_override_omit_rsnxe") {
        out.keys(c, "rsn_override_omit_rsnxe");
    }
}
