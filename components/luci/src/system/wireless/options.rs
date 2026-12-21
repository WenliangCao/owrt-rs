//! Keep the option catalog inside the CGI. The browser submits values,
//! never option metadata, paths to rpcd methods or a list of removals.
//! Labels and help are the installed LuCI strings for both image roots.
use super::super::{
    check::wireless::protected_default,
    control::{Control::*, Field, Options, Renderer, field},
    files, members, package,
};
use super::{
    Call, Config, Json, Page, Session, Status, escape, flag,
    frequency::Spectrum,
    state::{Network, Radio, State},
    string, text,
};
use crate::overview::{fetch, natural, num};
use std::fmt::Write as _;

pub(super) struct Tab {
    pub name: &'static str,
    pub title: &'static str,
    pub fields: Vec<Field>,
}

pub(super) struct Catalog {
    pub radio: [Tab; 2],
    pub interface: [Tab; 5],
    pub spectrum: Spectrum,
    pub support: Support,
}

pub(super) struct Support(Json);

impl Support {
    fn side(&self, ap: bool) -> &Json {
        self.0
            .get(if ap { "hostapd" } else { "wpasupplicant" })
            .unwrap_or(&Json::Null)
    }
    fn ap(&self, key: &str) -> bool {
        flag(self.side(true), key)
    }
    fn either(&self, key: &str) -> bool {
        self.ap(key) || flag(self.side(false), key)
    }
    fn present(&self, ap: bool) -> bool {
        matches!(self.side(ap), Json::Object(_) | Json::Bool(true))
    }
    pub fn bundle(&self) -> bool {
        flag(&self.0, "cabundle")
    }
    pub fn allowed(&self, mode: &str, auth: &str) -> bool {
        let ap = matches!(mode, "ap" | "ap-wds");
        let side = self.side(ap);
        match auth {
            "psk" | "psk2" | "psk-mixed" => self.present(ap),
            "wep-open" | "wep-shared" => flag(side, "wep") || matches!(mode, "ahdemo" | "adhoc"),
            "sae" | "sae-mixed" | "sae-compat" => flag(side, "sae"),
            "wpa" | "wpa2" => flag(side, "eap"),
            "wpa3" | "wpa3-192" | "wpa3-mixed" => flag(side, "suiteb192") && flag(side, "eap"),
            "owe" => flag(side, "owe"),
            "" | "none" => true,
            _ => false,
        }
    }

    fn crypto(&self, p: &Page, six: bool) -> Options {
        let eap = self.either("eap");
        let suite = eap && self.either("suiteb192");
        let wpa = self.present(true) || self.present(false);
        let wep = self.either("wep");
        let sae = self.either("sae");
        let strong = p.t("strong security");
        let medium = p.t("medium security");
        let weak = p.t("weak security");
        let open = p.t("open network");
        let mut out = Options::new();
        for (id, label, level, show) in [
            ("wpa3-192", "WPA3-EAP 192-bit Mode", &strong, suite),
            ("psk2", "WPA2-PSK", &strong, wpa && !six),
            ("wpa2", "WPA2-EAP", &strong, eap && !six),
            ("wpa3", "WPA3-EAP", &strong, suite),
            (
                "wpa3-mixed",
                "WPA2-EAP/WPA3-EAP Mixed Mode",
                &strong,
                suite && !six,
            ),
            ("sae", "WPA3-SAE", &strong, sae),
            (
                "sae-mixed",
                "WPA2-PSK/WPA3-SAE Mixed Mode",
                &strong,
                sae && !six,
            ),
            (
                "sae-compat",
                "WPA2-PSK/WPA3-SAE Compatibility Mode",
                &strong,
                self.ap("sae") && !six,
            ),
            (
                "psk-mixed",
                "WPA-PSK/WPA2-PSK Mixed Mode",
                &medium,
                wpa && !six,
            ),
            ("wpa", "WPA-EAP", &medium, eap && !six),
            ("psk", "WPA-PSK", &weak, wpa && !six),
            ("wep-open", "WEP Open System", &weak, wep && !six),
            ("wep-shared", "WEP Shared Key", &weak, wep && !six),
            ("owe", "OWE", &open, self.either("owe")),
            ("none", "No Encryption", &open, !six),
        ] {
            if show {
                let label = if id == "none" || id.starts_with("wep") {
                    p.t(label)
                } else {
                    label.into()
                };
                out.push((id.into(), format!("{label} ({level})")));
            }
        }
        out
    }

    fn supported(&self, key: &str) -> bool {
        match key {
            "ocv" => self.either("ocv"),
            "wps_pushbutton" => self.ap("wps") && self.present(false),
            "ieee80211k"
            | "rrm_neighbor_report"
            | "rrm_beacon_report"
            | "time_advertisement"
            | "time_zone"
            | "wnm_sleep_mode"
            | "wnm_sleep_mode_no_keys"
            | "bss_transition"
            | "proxy_arp" => self.ap("eap"),
            "ieee80211r"
            | "nasid"
            | "mobility_domain"
            | "reassociation_deadline"
            | "ft_over_ds"
            | "ft_psk_generate_local"
            | "r0_key_lifetime"
            | "r1_key_holder"
            | "pmk_r1_push"
            | "r0kh"
            | "r1kh" => self.ap("11r") || self.ap("eap"),
            _ => true,
        }
    }
}

fn networks(p: &Page, state: &State, cfg: &Config) -> Options {
    let mut links = Options::new();
    for (name, row) in cfg.network.iter() {
        if name == "loopback"
            || text(row, ".type") != Some("interface")
            || matches!(
                text(row, "proto"),
                Some(
                    "pppoe"
                        | "ppp"
                        | "pptp"
                        | "l2tp"
                        | "wireguard"
                        | "6in4"
                        | "6to4"
                        | "6rd"
                        | "dslite"
                        | "map"
                        | "gre"
                        | "gretap"
                )
            )
        {
            continue;
        }
        let mut label = format!(r#"<span class="ifacebadge">{}: "#, escape(name));
        if let Some((_, device)) = state
            .devices
            .interfaces()
            .find(|&(n, d)| n == name && !d.is_empty())
        {
            let (icon, title) = state.devices.badge(p, device, true);
            let _ = write!(
                label,
                r#"<img title="{title}" src="/luci-static/resources/icons/{icon}.svg">"#
            );
        } else {
            let _ = write!(
                label,
                r#"<em class="hide-close">({})</em><em class="hide-open">-</em>"#,
                p.t("no interfaces attached")
            );
        }
        label.push_str("</span>");
        links.push((name.into(), label));
    }
    links.sort_by(|a, b| natural(&a.0, &b.0));
    links
}

pub(super) struct Context<'a> {
    pub cfg: &'a Config,
    pub state: &'a State,
    pub radio: &'a Radio<'a>,
    pub net: &'a Network<'a>,
}

impl Context<'_> {
    pub fn load(
        &self,
        r: &Renderer,
        bus: &mut impl Call,
        s: &Session,
        render: bool,
    ) -> Result<Catalog, Status> {
        let p = r.page;
        let radio = self.radio;
        let net = self.net;
        // These two option descriptions contain escaped metavariables,
        // not tags. Decode those entities only after the markup allowlist.
        let attribute_help = || {
            r.tr("Attributes to add/replace in each request.<br>Format:<code>&lt;attr_id&gt;[:&lt;syntax:value&gt;]</code><br><code>syntax: s = string (UTF-8); d = integer; x = octet string</code>").replace("&amp;lt;","&lt;").replace("&amp;gt;","&gt;")
        };
        if text(radio.cfg, "type") != Some("mac80211") {
            return Err(Status::Bad);
        }
        let support = Support(
            s.invoke(bus, "luci", "getFeatures", [])
                .map_err(Status::Ubus)?,
        );
        let mut query = |method| {
            s.invoke(bus, "iwinfo", method, [("device", string(radio.id))])
                .unwrap_or(Json::Null)
        };
        fn results(data: &Json) -> &[Json] {
            data.get("results")
                .and_then(Json::as_array)
                .unwrap_or_default()
        }
        let spectrum = Spectrum::new(
            radio.info(),
            support.side(true),
            results(&query("freqlist")),
        );
        let mut power = r.options(&[("", "driver default")]);
        for level in results(&query("txpowerlist")) {
            if let (Some(dbm), Some(mw)) = (num(level, "dbm"), num(level, "mw")) {
                power.push((dbm.to_string(), format!("{dbm} dBm ({mw} mW)")));
            }
        }
        let mut countries = Vec::new();
        for c in results(&query("countrylist")) {
            if let (Some(code), Some(name)) = (text(c, "iso3166"), text(c, "country")) {
                countries.push((code.into(), format!("{} - {}", escape(code), escape(name))));
            }
        }
        if !countries.is_empty() {
            countries.insert(0, (String::new(), p.t("driver default")))
        }
        let mut modes = r.options(&[
            ("ap", "Access Point"),
            ("sta", "Client"),
            ("adhoc", "Ad-Hoc"),
        ]);
        let mesh_help = if support.either("mesh") {
            modes.push(("mesh".into(), "802.11s".into()));
            String::new()
        } else {
            format!(
                r#"<a id="installmesh" href="/cgi-bin/luci/admin/system/package-manager?query=wpad-mesh" target="_blank" rel="noreferrer">{}</a>"#,
                p.t("802.11s? Install mesh wpad")
            )
        };
        modes.extend(r.options(&[("ahdemo", "Pseudo Ad-Hoc (ahdemo)"), ("monitor", "Monitor")]));
        for (id, label) in [("ap-wds", "Access Point"), ("sta-wds", "Client")] {
            modes.push((id.into(), format!("{} ({})", p.t(label), p.t("WDS"))));
        }
        let auth = support.crypto(p, text(radio.cfg, "band") == Some("6g"));
        let enc = text(net.cfg, "encryption")
            .unwrap_or("none")
            .split('+')
            .next()
            .unwrap_or("");
        let compat = if enc == "sae-compat"
            && text(radio.cfg, "htmode").is_some_and(|v| v.starts_with("EHT"))
        {
            "1"
        } else {
            "0"
        };
        let current = if text(net.cfg, "macaddr").is_some() {
            p.t("no override")
        } else {
            escape(text(net.info(), "bssid").unwrap_or("undefined"))
        };
        let macs = vec![
            (
                String::new(),
                p.t("driver default (%s)").replace("%s", &current),
            ),
            ("random".into(), p.t("randomly generated")),
        ];
        let tz = if render && support.ap("eap") {
            package(bus, s, "system")
                .ok()
                .and_then(|rows| {
                    members(&rows)
                        .iter()
                        .find(|(_, row)| text(row, ".type") == Some("system"))
                        .and_then(|(_, row)| text(row, "timezone"))
                        .map(|tz| vec![(tz.into(), escape(tz))])
                })
                .unwrap_or_default()
        } else {
            vec![]
        };
        let hints = if render {
            fetch(bus, s, "luci-rpc", "getHostHints")
        } else {
            Json::Null
        };
        let choices = members(&hints)
            .iter()
            .filter_map(|(mac, hint)| {
                if !super::super::check::wireless::mac(mac) {
                    return None;
                }
                let label = text(hint, "name")
                    .map_or_else(|| mac.to_owned(), |n| format!("{mac} ({})", escape(n)));
                Some((mac.clone(), label))
            })
            .collect::<Options>();
        let links = if render {
            networks(p, self.state, self.cfg)
        } else {
            vec![]
        };
        let mut devices = vec![(String::new(), format!("<em>{}</em>", p.t("unspecified")))];
        for id in self.state.devices.physical_names() {
            let (icon, title) = self.state.devices.badge(p, id, true);
            devices.push((id.to_owned(),format!(r#"<span class="ifacebadge"><img title="{title}" src="/luci-static/resources/icons/{icon}.svg"> {}</span>"#,escape(id))));
        }
        let mut file = |key| {
            if render {
                text(net.cfg, key).and_then(|path| files::size(bus, s, path))
            } else {
                None
            }
        };
        let radio_general=Tab{name:"general",title:"General Setup",fields:vec![
field("legacy_rates","Allow legacy 802.11b rates",Flag).help(r.tr("Legacy or badly behaving devices may require legacy 802.11b rates to interoperate. Airtime efficiency may be significantly reduced where these are used. It is recommended to not allow 802.11b rates where possible.")),
field("txpower","Maximum transmit power",Select(power)).help(r.tr("Specifies the maximum transmit power the wireless radio may use. Depending on regulatory requirements and wireless usage, the actual transmit power may be reduced by the driver.")),
field("country","Country Code",if countries.is_empty(){Text}else{Select(countries)}),
]};
        #[cfg(feature = "openwrt-25-12-7")]
        let radio_general = {
            let mut tab = radio_general;
            tab.fields.insert(0, field("acs_exclude_dfs", "Exclude DFS channels", Flag).help(r.tr("Automatic channel selection skips the DFS channels. These need a radar check of 1 to 10 minutes before the access point starts, and the access point has to leave the channel when a radar is detected. Where all 5 GHz channels are DFS channels, no channel is found then.")));
            tab
        };
        let radio_advanced=Tab{name:"advanced",title:"Advanced Settings",fields:vec![
field("cell_density","Coverage cell density",Select(r.options(&[("0","Disabled"),("1","Normal"),("2","High"),("3","Very High")]))).help(r.tr("Configures data rates based on the coverage cell density. Normal configures basic rates to 6, 12, 24 Mbps if legacy 802.11b rates are not used else to 5.5, 11 Mbps. High configures basic rates to 12, 24 Mbps if legacy 802.11b rates are not used else to the 11 Mbps rate. Very High configures 24 Mbps as the basic rate. Supported rates lower than the minimum basic rate are not offered.")),
field("distance","Distance Optimization",Text).help(r.tr("Distance to farthest network member in meters. Set only for distances above one kilometer; otherwise it is harmful.")).hint("auto"),
field("frag","Fragmentation Threshold",Text).hint(p.lang.tr("off")),
field("rts","RTS/CTS Threshold",Text).hint(p.lang.tr("off")),
field("noscan","Force 40MHz mode",Flag).help(r.tr("Always use 40MHz channels even if the secondary channel overlaps. Using this option does not comply with IEEE 802.11n-2009!")),
field("beacon_int","Beacon Interval",Text).hint(p.lang.tr("100")),
field("rxldpc","Rx LDPC",Flag).help(r.tr("Low-Density Parity-Check")).default("1"),
field("ldpc","Tx LDPC",Flag).default("1"),
]};
        let interface_general=Tab{name:"general",title:"General Setup",fields:vec![
field("mode","Mode",Select(modes)).help(mesh_help),
field("mesh_id","Mesh Id",Text),
field("ssid","<abbr title=\"Extended Service Set Identifier\">ESSID</abbr>",Text),
field("bssid","<abbr title=\"Basic Service Set Identifier\">BSSID</abbr>",Text),
field("network","Network",Ports(links)).help(r.tr("Choose the network(s) you want to attach to this wireless interface or fill out the <em>custom</em> field to define a new network.")),
field("hidden","Hide <abbr title=\"Extended Service Set Identifier\">ESSID</abbr>",Flag).help(r.tr("Where the ESSID is hidden, clients may fail to roam and airtime efficiency may be significantly reduced.")),
field("wmm","WMM Mode",Flag).help(r.tr("Where Wi-Fi Multimedia (WMM) Mode QoS is disabled, clients may be limited to 802.11a/802.11g rates.")).default("1"),
]};
        let interface_encryption=Tab{name:"encryption",title:"Wireless Security",fields:vec![
field("encryption","Encryption",Select(auth)),
field("cipher","Cipher",Select(r.options(&[("auto","auto"),("ccmp","Force CCMP (AES)"),("ccmp256","Force CCMP-256 (AES)"),("gcmp","Force GCMP (AES)"),("gcmp256","Force GCMP-256 (AES)"),("tkip","Force TKIP"),("tkip+ccmp","Force TKIP and CCMP (AES)")]))),
field("ppsk","Enable Private PSK (PPSK)",Flag).help(r.tr("Private Pre-Shared Key (PPSK) allows the use of different Pre-Shared Key for each STA MAC address. Private MAC PSKs are stored on the RADIUS server.")),
field("auth_server","RADIUS Authentication Server",Text),
field("auth_port","RADIUS Authentication Port",Text).hint(p.lang.tr("1812")),
field("auth_secret","RADIUS Authentication Secret",Password),
field("acct_server","RADIUS Accounting Server",Text),
field("acct_port","RADIUS Accounting Port",Text).hint(p.lang.tr("1813")),
field("acct_secret","RADIUS Accounting Secret",Password),
field("radius_auth_req_attr","RADIUS Access-Request attributes",List).help(attribute_help()).hint(p.lang.tr("126:s:Operator")),
field("radius_acct_req_attr","RADIUS Accounting-Request attributes",List).help(attribute_help()).hint(p.lang.tr("77:x:74657374696e67")),
field("dynamic_vlan","RADIUS Dynamic VLAN Assignment",Select(r.options(&[("0","Disabled"),("1","Optional"),("2","Required")]))).help(r.tr("Required: Rejects auth if RADIUS server does not provide appropriate VLAN attributes.")),
field("per_sta_vif","RADIUS Per STA VLAN",Flag).help(r.tr("Each STA is assigned its own AP_VLAN interface.")),
field("vlan_naming","RADIUS VLAN Naming",Flag).help(r.tr("Off: <code>vlanXXX</code>, e.g., <code>vlan1</code>. On: <code>vlan_tagged_interface.XXX</code>, e.g. <code>eth0.1</code>.")).default("1"),
field("vlan_tagged_interface","RADIUS VLAN Tagged Interface",BoundedDevice(devices)).help(r.tr("E.g. eth0, eth1")),
field("vlan_bridge","RADIUS VLAN Bridge Naming Scheme",Text).help(r.tr("E.g. <code>br-vlan</code> or <code>brvlan</code>.")),
field("dae_client","DAE-Client",Text).help(r.tr("Dynamic Authorization Extension client.")),
field("dae_port","DAE-Port",Text).help(r.tr("Dynamic Authorization Extension port.")).hint(p.lang.tr("3799")),
field("dae_secret","DAE-Secret",Password).help(r.tr("Dynamic Authorization Extension secret.")),
field("rsn_preauth","RSN Preauth",Flag).help(r.tr("Robust Security Network (RSN): Allow roaming preauth for WPA2-EAP networks (and advertise it in WLAN beacons). Only works if the specified network interface is a bridge. Shortens the time-critical reassociation process.")),
field("_wpa_key","Key",Password),
field("_wep_key","Used Key Slot",Select((1..=4).map(|n|(n.to_string(),p.t("Key #%d").replace("%d",&n.to_string()))).collect())),
field("key1","Key #1",Password),
field("key2","Key #2",Password),
field("key3","Key #3",Password),
field("key4","Key #4",Password),
field("eap_type","EAP-Method",Select(r.options(&[("tls","TLS"),("ttls","TTLS"),("peap","PEAP"),("fast","FAST")]))),
field("ca_cert_usesystem","Use system certificates",Flag).help(r.tr("Validate server certificate using built-in system CA bundle,<br>requires the \"ca-bundle\" package")),
field("ca_cert","Path to CA-Certificate",File(file("ca_cert"))),
field("subject_match","Certificate constraint (Subject)",Text).help(r.tr("Certificate constraint substring - e.g. /CN=wifi.mycompany.com<br />See `logread -f` during handshake for actual values")),
field("altsubject_match","Certificate constraint (SAN)",List).help(r.tr("Certificate constraint(s) via Subject Alternate Name values<br />(supported attributes: EMAIL, DNS, URI) - e.g. DNS:wifi.mycompany.com")),
field("domain_match","Certificate constraint (Domain)",List).help(r.tr("Certificate constraint(s) against DNS SAN values (if available)<br />or Subject CN (exact match)")),
field("domain_suffix_match","Certificate constraint (Wildcard)",List).help(r.tr("Certificate constraint(s) against DNS SAN values (if available)<br />or Subject CN (suffix match)")),
field("client_cert","Path to Client-Certificate",File(file("client_cert"))),
field("private_key","Path to Private Key",File(file("private_key"))),
field("private_key_passwd","Password of Private Key",Password),
field("auth","Authentication",Select(r.options(&[("PAP","PAP"),("CHAP","CHAP"),("MSCHAP","MSCHAP"),("MSCHAPV2","MSCHAPv2"),("EAP-GTC","EAP-GTC"),("EAP-MD5","EAP-MD5"),("EAP-MSCHAPV2","EAP-MSCHAPv2"),("EAP-TLS","EAP-TLS")]))),
field("ca_cert2_usesystem","Use system certificates for inner-tunnel",Flag).help(r.tr("Validate server certificate using built-in system CA bundle,<br>requires the \"ca-bundle\" package")),
field("ca_cert2","Path to inner CA-Certificate",File(file("ca_cert2"))),
field("subject_match2","Inner certificate constraint (Subject)",Text).help(r.tr("Certificate constraint substring - e.g. /CN=wifi.mycompany.com<br />See `logread -f` during handshake for actual values")),
field("altsubject_match2","Inner certificate constraint (SAN)",List).help(r.tr("Certificate constraint(s) via Subject Alternate Name values<br />(supported attributes: EMAIL, DNS, URI) - e.g. DNS:wifi.mycompany.com")),
field("domain_match2","Inner certificate constraint (Domain)",List).help(r.tr("Certificate constraint(s) against DNS SAN values (if available)<br />or Subject CN (exact match)")),
field("domain_suffix_match2","Inner certificate constraint (Wildcard)",List).help(r.tr("Certificate constraint(s) against DNS SAN values (if available)<br />or Subject CN (suffix match)")),
field("client_cert2","Path to inner Client-Certificate",File(file("client_cert2"))),
field("private_key2","Path to inner Private Key",File(file("private_key2"))),
field("private_key2_passwd","Password of inner Private Key",Password),
field("identity","Identity",Text),
field("anonymous_identity","Anonymous Identity",Text),
field("password","Password",Password),
field("ieee80211w","802.11w Management Frame Protection",Select(r.options(&[("0","Disabled"),("1","Optional"),("2","Required")]))).help(r.tr("Note: Some wireless drivers do not fully support 802.11w. E.g. mwlwifi may have problems")).default(protected_default(enc)),
field("ieee80211w_max_timeout","802.11w maximum timeout",Text).help(r.tr("802.11w Association SA Query maximum timeout")).hint(p.lang.tr("1000")),
field("ieee80211w_retry_timeout","802.11w retry timeout",Text).help(r.tr("802.11w Association SA Query retry timeout")).hint(p.lang.tr("201")),
field("ocv","Operating Channel Validation",Select(r.options(&[("0","Disabled"),("1","Enabled"),("2","Enabled (workaround mode)")]))).help(r.tr("Note: Workaround mode allows a STA that claims OCV capability to connect even if the STA doesn't send OCI or negotiate PMF.")).default("0"),
field("wpa_disable_eapol_key_retries","Enable key reinstallation (KRACK) countermeasures",Flag).help(r.tr("Complicates key reinstallation attacks on the client side by disabling retransmission of EAPOL-Key frames that are used to install keys. This workaround might cause interoperability issues and reduced robustness of key negotiation especially in environments with heavy traffic load.")),
field("gcmp256","GCMP-256 pairwise cipher",Flag).help(r.tr("Advertise the GCMP-256 pairwise cipher. Mandatory for Wi-Fi 7 (EHT) and recommended otherwise, but some clients and chipsets fail to associate when it is offered. Enabled by default only in Compatibility Mode on a Wi-Fi 7 (EHT) radio, disabled otherwise.")).default(compat),
field("sae_ext_key","SAE-EXT-KEY (SAE-GDH)",Flag).help(r.tr("Advertise the SAE-EXT-KEY AKM (SAE using a group-dependent hash). Mandatory for Wi-Fi 7 (EHT) and recommended otherwise, but some clients misbehave when it is offered, in particular together with 802.11r Fast Transition. Enabled by default only in Compatibility Mode on a Wi-Fi 7 (EHT) radio, disabled otherwise.")).default(compat),
field("transition_disable","Transition Disable",OnFlag).help(r.tr("Signal Transition Disable (WPA3 Specification v3.5 section 13) so that a client which has connected once no longer downgrades to a weaker security mode for this SSID. The advertised bitmap is derived from the encryption mode.")),
field("wps_pushbutton","Enable WPS pushbutton, requires WPA(2)-PSK/WPA3-SAE",Flag),
]};
        let interface_macfilter = Tab {
            name: "macfilter",
            title: "MAC-Filter",
            fields: vec![
                field(
                    "macfilter",
                    "MAC Address Filter",
                    Select(r.options(&[
                        ("", "disable"),
                        ("allow", "Allow listed only"),
                        ("deny", "Allow all except listed"),
                    ])),
                ),
                field(
                    "maclist",
                    "MAC-List",
                    if choices.is_empty() {
                        List
                    } else {
                        Choices(choices)
                    },
                ),
            ],
        };
        let interface_advanced=Tab{name:"advanced",title:"Advanced Settings",fields:vec![
field("mesh_fwding","Forward mesh peer traffic",Flag).default("1"),
field("mesh_rssi_threshold","RSSI threshold for joining mesh",Text).help(r.tr("0 = not using RSSI threshold, 1 = do not change driver default Units: dBm. Where -255 is weakest, and -10 is strong.")).default("0"),
field("multicast_to_unicast_all","Multi To Unicast",Flag).help(r.tr("ARP, IPv4 and IPv6 (even 802.1Q) with multicast destination MACs are unicast to the STA MAC address. Note: This is not Directed Multicast Service (DMS) in 802.11v. Note: might break receiver STA multicast expectations.")),
field("isolate","Isolate Clients",Flag).help(r.tr("Prevents client-to-client communication")),
field("bridge_isolate","Isolate Bridge Port",Flag).help(r.tr("Prevents communication only with targets on isolated bridge ports (while allowing it with targets on non-isolated ones). This also prevents client-to-client communication on the same interface when the WiFi device is in AP mode.")),
field("ifname","Interface name",Text).help(r.tr("Override default interface name")).hint(text(net.live,"ifname").unwrap_or("")),
field("macaddr","MAC address",Combo(macs)).help(r.tr("Override default MAC address - the range of usable addresses might be limited by the driver")),
field("short_preamble","Short Preamble",Flag).default("1"),
field("dtim_period","DTIM Interval",Text).help(r.tr("Delivery Traffic Indication Message Interval")).hint(p.lang.tr("2")),
field("wpa_group_rekey","Time interval for rekeying GTK",Text).help(r.tr("sec")).hint(p.lang.tr("600")),
field("skip_inactivity_poll","Disable Inactivity Polling",Flag),
field("max_inactivity","Station inactivity limit",Text).help(r.tr("802.11v: BSS Max Idle. Units: seconds.")).hint(p.lang.tr("300")),
field("max_listen_interval","Maximum allowed Listen Interval",Text).hint(p.lang.tr("65535")),
field("disassoc_low_ack","Disassociate On Low Acknowledgement",Flag).help(r.tr("Allow AP mode to disconnect STAs based on low ACK condition")).default("1"),
]};
        let interface_roaming=Tab{name:"roaming",title:"WLAN roaming",fields:vec![
field("ieee80211r","802.11r Fast Transition",Flag).help(r.tr("Enables fast roaming among access points that belong to the same Mobility Domain")),
field("nasid","NAS ID",Text).help(r.tr("Used for two different purposes: RADIUS NAS ID and 802.11r R0KH-ID. Not needed with normal WPA(2)-PSK.")),
field("mobility_domain","Mobility Domain",Text).help(r.tr("4-character hexadecimal ID")).hint(p.lang.tr("automatically derived from SSID")),
field("reassociation_deadline","Reassociation Deadline",Text).help(r.tr("time units (TUs / 1.024 ms) [1000-65535]")).hint(p.lang.tr("20000")),
field("ft_over_ds","FT protocol",Select(r.options(&[("0","FT over the Air"),("1","FT over DS")]))),
field("ft_psk_generate_local","Generate PMK locally",Flag).help(r.tr("When using a PSK, the PMK can be automatically generated. When enabled, the R0/R1 key options below are not applied. Disable this to use the R0 and R1 key options.")).default("1"),
field("r0_key_lifetime","R0 Key Lifetime",Text).help(r.tr("minutes")).hint(p.lang.tr("10000")),
field("r1_key_holder","R1 Key Holder",Text).help(r.tr("6-octet identifier as a hex string - no colons")).hint(p.lang.tr("automatically derived from Mobility Domain and PSK")),
field("pmk_r1_push","PMK R1 Push",Flag),
field("r0kh","External R0 Key Holder List",List).help(r.tr("List of R0KHs in the same Mobility Domain. <br />Format: MAC-address,NAS-Identifier,256-bit key as hex string. <br />This list is used to map R0KH-ID (NAS Identifier) to a destination MAC address when requesting PMK-R1 key from the R0KH that the STA used during the Initial Mobility Domain Association.")),
field("r1kh","External R1 Key Holder List",List).help(r.tr("List of R1KHs in the same Mobility Domain. <br />Format: MAC-address,R1KH-ID as 6 octets with colons,256-bit key as hex string. <br />This list is used to map R1KH-ID to a destination MAC address when sending PMK-R1 key from the R0KH. This is also the list of authorized R1KHs in the MD that can request PMK-R1 keys.")),
field("ieee80211k","802.11k RRM",Flag).help(r.tr("Radio Resource Measurement - Sends beacons to assist roaming. Not all clients support this.")),
field("rrm_neighbor_report","Neighbour Report",Flag).help(r.tr("802.11k: Enable neighbor report via radio measurements.")).default("1"),
field("rrm_beacon_report","Beacon Report",Flag).help(r.tr("802.11k: Enable beacon report via radio measurements.")).default("1"),
field("time_advertisement","Time advertisement",Select(r.options(&[("0","Disabled"),("2","Enabled")]))).help(r.tr("802.11v: Time Advertisement in management frames.")),
field("time_zone","Time zone",Combo(tz)).help(r.tr("802.11v: Local Time Zone Advertisement in management frames.")),
field("wnm_sleep_mode","WNM Sleep Mode",Flag).help(r.tr("802.11v: Wireless Network Management (WNM) Sleep Mode (extended sleep mode for stations).")),
field("wnm_sleep_mode_no_keys","WNM Sleep Mode Fixes",Flag).help(r.tr("802.11v: Wireless Network Management (WNM) Sleep Mode Fixes: Prevents reinstallation attacks.")),
field("bss_transition","BSS Transition",Flag).help(r.tr("802.11v: Basic Service Set (BSS) transition management.")),
field("proxy_arp","ProxyARP",Flag).help(r.tr("802.11v: Proxy ARP enables non-AP STA to remain in power-save for longer.")),
]};
        let radio = [radio_general, radio_advanced];
        let mut interface = [
            interface_general,
            interface_encryption,
            interface_macfilter,
            interface_advanced,
            interface_roaming,
        ];
        for tab in &mut interface {
            tab.fields.retain(|f| support.supported(f.key));
        }
        Ok(Catalog {
            radio,
            interface,
            spectrum,
            support,
        })
    }
}
