//! Wireless form rules, used by Wasm and checked again before staging.
//! Browser passphrase lengths count UTF-16 code units. SSIDs are octets
//! in beacon frames; never silently truncate one to fit.
use super::interfaces::identifier;

pub fn ssid(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && !s.chars().any(char::is_control)
}

pub fn wpa(value: &str) -> Option<&'static str> {
    let n = value.encode_utf16().count();
    if n == 64 {
        (!value.bytes().all(|n| n.is_ascii_hexdigit())).then_some("valid hexadecimal WPA key")
    } else {
        (!(8..=63).contains(&n)).then_some("key between 8 and 63 characters")
    }
}

pub fn wep(value: &str) -> Option<&'static str> {
    let s = value.strip_prefix("s:").unwrap_or(value);
    match s.encode_utf16().count() {
        5 | 13 => None,
        10 | 26 => {
            (!s.bytes().all(|n| n.is_ascii_hexdigit())).then_some("valid hexadecimal WEP key")
        }
        _ => Some("key with either 5 or 13 characters"),
    }
}

pub fn mac(s: &str) -> bool {
    s.len() == 17
        && s.split(':')
            .all(|pair| pair.len() == 2 && pair.bytes().all(|n| n.is_ascii_hexdigit()))
        && u8::from_str_radix(&s[..2], 16).is_ok_and(|n| n & 1 == 0)
        && s != "00:00:00:00:00:00"
}

pub fn join_problem(key: &str, raw: &str) -> Option<&'static str> {
    if raw.chars().any(char::is_control) {
        return Some("non-empty value");
    }
    match key {
        "ssid" if !ssid(raw) => Some("non-empty value"),
        "name" if !identifier(raw) => Some("valid UCI identifier"),
        "zone" if !raw.is_empty() && !identifier(raw) => Some("valid UCI identifier"),
        "bssid" if !mac(raw) => Some("valid MAC address"),
        "wpa" => wpa(raw),
        "wep" => wep(raw),
        _ => None,
    }
}

pub fn protected_default(cipher: &str) -> &'static str {
    match cipher {
        "sae" | "owe" | "wpa3" | "wpa3-mixed" => "2",
        "sae-mixed" => "1",
        _ => "0",
    }
}

pub fn visible<'a>(key: &str, get: impl Fn(&str) -> Option<&'a str>) -> bool {
    let mode = get("mode").unwrap_or("");
    let ap = matches!(mode, "ap" | "ap-wds");
    let sta = matches!(mode, "sta" | "sta-wds");
    let auth = get("encryption").unwrap_or("");
    let psk = matches!(auth, "psk" | "psk2" | "psk-mixed");
    let sae = matches!(auth, "sae" | "sae-mixed" | "sae-compat");
    let mixed = matches!(auth, "psk2" | "psk-mixed");
    let enterprise = matches!(auth, "wpa" | "wpa2" | "wpa3" | "wpa3-mixed" | "wpa3-192");
    let modern = matches!(auth, "wpa2" | "wpa3" | "wpa3-mixed");
    let server = ap && enterprise;
    let supplicant = sta && enterprise;
    let tls = supplicant && get("eap_type") == Some("tls");
    let tunneled = supplicant && matches!(get("eap_type"), Some("peap" | "ttls" | "fast"));
    let inner = tunneled && get("auth") == Some("EAP-TLS");
    let private = ap && psk && get("ppsk") == Some("1");
    let protected = (ap || sta) && (mixed || modern || matches!(auth, "sae" | "sae-mixed" | "owe"));
    let roam = ap && (mixed || sae || modern);
    let fast = (roam || ap && auth == "wpa3-192") && get("ieee80211r") == Some("1");
    match key {
        "acs_exclude_dfs" => get("band") == Some("5g") && get("channel") == Some("auto"),
        "legacy_rates" => get("band") == Some("2g"),
        "ldpc" => get("rxldpc") == Some("1"),
        "mesh_id" | "mesh_fwding" | "mesh_rssi_threshold" => mode == "mesh",
        "ssid" => mode != "mesh",
        "bssid" => sta || mode == "adhoc",
        "wmm" | "hidden" | "isolate" | "macfilter" | "ieee80211k" => ap,
        "maclist" => ap && matches!(get("macfilter"), Some("allow" | "deny")),
        "encryption" => mode != "monitor",
        "cipher" => mode != "monitor" && (psk || enterprise || auth == "sae"),
        "ppsk" => ap && psk,
        "auth_server"
        | "auth_port"
        | "auth_secret"
        | "dynamic_vlan"
        | "per_sta_vif"
        | "vlan_naming"
        | "vlan_tagged_interface"
        | "vlan_bridge" => private || server,
        "acct_server"
        | "acct_port"
        | "acct_secret"
        | "radius_auth_req_attr"
        | "radius_acct_req_attr"
        | "dae_client"
        | "dae_port"
        | "dae_secret" => server,
        "rsn_preauth" => ap && modern,
        "eap_type"
        | "ca_cert_usesystem"
        | "subject_match"
        | "altsubject_match"
        | "domain_match"
        | "domain_suffix_match" => supplicant,
        "ca_cert" => supplicant && get("ca_cert_usesystem") != Some("1"),
        "client_cert" | "private_key" | "private_key_passwd" => tls,
        "auth" | "password" => tunneled,
        "ca_cert2_usesystem"
        | "subject_match2"
        | "altsubject_match2"
        | "domain_match2"
        | "domain_suffix_match2"
        | "client_cert2"
        | "private_key2"
        | "private_key2_passwd" => inner,
        "ca_cert2" => inner && get("ca_cert2_usesystem") != Some("1"),
        "identity" | "anonymous_identity" => tls || tunneled,
        "_wep_key" | "key1" | "key2" | "key3" | "key4" => {
            mode != "monitor" && matches!(auth, "wep-open" | "wep-shared")
        }
        "_wpa_key" => (ap || sta || matches!(mode, "adhoc" | "mesh")) && (psk || sae) && !private,
        "ieee80211w" => protected,
        "ieee80211w_max_timeout" | "ieee80211w_retry_timeout" | "ocv" => {
            protected && matches!(get("ieee80211w"), Some("1" | "2"))
        }
        "wpa_disable_eapol_key_retries" => roam,
        "ieee80211r" => roam || ap && auth == "wpa3-192",
        "rrm_neighbor_report" | "rrm_beacon_report" => ap && get("ieee80211k") == Some("1"),
        "wps_pushbutton" => mode != "monitor" && (psk || sae),
        "gcmp256" | "sae_ext_key" => ap && sae,
        "transition_disable" => ap && matches!(auth, "sae" | "wpa3" | "wpa3-192" | "owe"),
        "ft_psk_generate_local" => fast && mixed,
        "nasid" => fast || server,
        "mobility_domain"
        | "reassociation_deadline"
        | "ft_over_ds"
        | "r0_key_lifetime"
        | "r1_key_holder"
        | "pmk_r1_push"
        | "r0kh"
        | "r1kh" => fast,
        _ => true,
    }
}

pub fn option_problem(key: &str, s: &str) -> Option<&'static str> {
    if s.chars().any(char::is_control) {
        return Some("valid string");
    }
    if s.is_empty() {
        return None;
    }
    let between = |lo, hi| {
        s.bytes().all(|b| b.is_ascii_digit())
            && s.parse::<u32>().is_ok_and(|v| (lo..=hi).contains(&v))
    };
    let hex = |n| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
    match key {
        "country"
            if s.len() != 2
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) =>
        {
            Some("Use ISO/IEC 3166 alpha2 country codes.")
        }
        "distance" if s != "auto" && !between(0, 114750) => Some("valid integer"),
        "frag" if !between(256, u32::MAX) => Some("valid integer"),
        "rts"
        | "wpa_group_rekey"
        | "max_inactivity"
        | "max_listen_interval"
        | "ieee80211w_max_timeout"
        | "ieee80211w_retry_timeout"
        | "r0_key_lifetime"
            if !between(0, u32::MAX) =>
        {
            Some("positive integer")
        }
        "beacon_int" if !between(15, 65535) => Some("valid integer"),
        "dtim_period" if !between(1, 255) => Some("valid integer"),
        "mesh_rssi_threshold" if !s.parse::<i16>().is_ok_and(|v| (-255..=1).contains(&v)) => {
            Some("valid integer")
        }
        "ssid" | "mesh_id" if !ssid(s) => Some("valid string"),
        "bssid" | "maclist" if !mac(s) => Some("valid MAC address"),
        "macaddr" if s != "random" && !mac(s) => Some("valid MAC address"),
        "network" if !identifier(s) => Some("valid UCI identifier"),
        "ifname" | "vlan_tagged_interface" | "vlan_bridge"
            if s.starts_with('@') || !super::interfaces::device(s) =>
        {
            Some("valid interface name")
        }
        "auth_server" | "acct_server" | "dae_client" if !super::host(s) => Some("valid hostname"),
        "auth_port" | "acct_port" | "dae_port" if !between(0, 65535) => Some("valid port number"),
        "mobility_domain" if !hex(4) => Some("valid hexadecimal value"),
        "reassociation_deadline" if !between(1000, 65535) => Some("valid integer"),
        "r1_key_holder" if !hex(12) => Some("valid hexadecimal value"),
        "_wpa_key" => wpa(s),
        "key1" | "key2" | "key3" | "key4" => wep(s),
        _ => None,
    }
}

pub fn incompatible(mode: &str, auth: &str, ocv: &str) -> Option<&'static str> {
    if ocv == "2" && !matches!(mode, "ap" | "ap-wds") {
        return Some("Workaround mode can only be used when acting as an access point.");
    }
    let supported = match mode {
        "monitor" => auth.is_empty(),
        "ap" | "ap-wds" => true,
        "sta" | "sta-wds" => auth != "sae-compat",
        "adhoc" => matches!(
            auth,
            "none" | "psk" | "psk2" | "psk-mixed" | "wep-open" | "wep-shared"
        ),
        "ahdemo" => matches!(auth, "none" | "wep-open" | "wep-shared"),
        "mesh" => matches!(auth, "sae" | "none"),
        _ => false,
    };
    (!supported).then_some("Unsupported encryption")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclude_dfs_requires_five_ghz_automatic_channel() {
        for band in [None, Some("2g"), Some("5g"), Some("6g")] {
            for channel in [None, Some("auto"), Some("36"), Some("100")] {
                assert_eq!(
                    visible("acs_exclude_dfs", |key| match key {
                        "band" => band,
                        "channel" => channel,
                        _ => None,
                    }),
                    band == Some("5g") && channel == Some("auto")
                );
            }
        }
    }

    #[test]
    fn browser_length_is_not_byte_length() {
        for i in 0..=70 {
            assert_eq!(wpa(&"x".repeat(i)).is_none(), (8..64).contains(&i));
            assert_eq!(wpa(&"0".repeat(i)).is_none(), (8..=64).contains(&i));
            assert_eq!(wep(&"0".repeat(i)).is_none(), matches!(i, 5 | 10 | 13 | 26));
            assert_eq!(
                wep(&format!("s:{}", "z".repeat(i))).is_none(),
                matches!(i, 5 | 13)
            );
            assert_eq!(ssid(&"界".repeat(i)), (1..=10).contains(&i));
        }
        assert!(wpa("😀😀😀😀").is_none());
        assert!(wpa("😀😀😀a").is_some());
        assert!(join_problem("wpa", "abcdefg\n").is_some());
    }

    #[test]
    fn bssid_is_neither_a_label_nor_a_multicast_address() {
        assert!(mac("Aa:bB:0c:00:FF:01"));
        for bad in [
            "00:00:00:00:00:00",
            "ff:ff:ff:ff:ff:ff",
            "01:00:00:00:00:00",
            "aa:bb:cc:dd:ee:",
            "aa:bb:cc:dd:ee:gf",
            "a:00:00:00:00:000",
            "../phy",
        ] {
            assert!(!mac(bad));
        }
    }
}
