//! Authentication and cipher negotiation shared by the wpad text generators.
//! The wire spelling of a UCI cipher is separate from the key-management
//! choice; an unknown authentication family never downgrades to open.
use super::{invalid, model::Device, phy::Band, schema::Fields, Result};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Auth {
    Open,
    Owe,
    Psk,
    Sae,
    Transition,
    Compat,
    Enterprise,
    Eap2,
    Eap192,
    MixedEap,
    Wps,
}

pub(super) struct Security {
    pub auth: Auth,
    pub wpa: u8,
    pub pairwise: Option<&'static str>,
    pub override_256: bool,
    ext: bool,
}

impl Security {
    pub fn from_config(d: &Device, c: &Fields, ap: bool, hardware_gcmp: bool) -> Result<Self> {
        use Auth::*;
        let raw = c.string("encryption");
        let (mode, cipher) = raw.split_once('+').unwrap_or((raw, ""));
        let (mut auth, wpa) = match mode {
            "" | "none" => (Open, 0),
            "owe" => (Owe, 2),
            "psk" => (Psk, 1),
            "psk2" => (Psk, 2),
            "psk-mixed" => (Psk, 3),
            "sae" | "psk3" => (Sae, 2),
            "sae-mixed" | "psk3-mixed" => (Transition, 2),
            "sae-compat" => (Compat, 2),
            "wpa" => (Enterprise, 1),
            "wpa2" => (Enterprise, 2),
            "wpa-mixed" => (Enterprise, 3),
            "wpa3" => (Eap2, 2),
            "wpa3-192" => (Eap192, 2),
            "wpa3-mixed" => (MixedEap, 2),
            "wps" if !ap => (Wps, 0),
            _ => return Err(invalid()),
        };
        let compat = auth == Compat && d.fields.string("htmode").starts_with("EHT");
        let option = |name| if c.has(name) { c.enabled(name) } else { compat };
        let gcmp = option("gcmp256") && hardware_gcmp;
        let pairwise = match cipher {
            "tkip+aes" | "tkip+ccmp" | "aes+tkip" | "ccmp+tkip" => Some("CCMP TKIP"),
            "ccmp256" => Some("CCMP-256"),
            "aes" | "ccmp" => Some("CCMP"),
            "tkip" => Some("TKIP"),
            "gcmp256" => Some("GCMP-256"),
            "gcmp" => Some("GCMP"),
            "" if auth == Eap192 => Some("GCMP-256"),
            "" if auth == Compat => Some("CCMP"),
            "" if wpa == 0 => None,
            "" if d.band == Band::Ghz60 => Some("GCMP"),
            "" if gcmp => Some("GCMP-256 CCMP"),
            "" => Some("CCMP"),
            _ => return Err(invalid()),
        };
        if ap && d.band == Band::Ghz6 {
            auth = match auth {
                Psk | Transition => Sae,
                Enterprise | MixedEap => Eap2,
                other => other,
            };
        }
        Ok(Self {
            auth,
            wpa,
            pairwise,
            override_256: auth == Compat && gcmp,
            ext: option("sae_ext_key"),
        })
    }

    pub fn group_cipher(&self) -> &'static str {
        match self.pairwise {
            Some("CCMP-256") => "BIP-CMAC-256",
            Some("GCMP") => "BIP-GMAC-128",
            Some("GCMP-256") => "BIP-GMAC-256",
            _ => "AES-128-CMAC",
        }
    }

    pub fn management(&self, c: &mut Fields, six: bool) {
        use Auth::*;
        if self.wpa == 0 {
            return;
        }
        let ft = c.enabled("ieee80211r");
        let mfp = c.enabled("ieee80211w");
        let mut keys = vec![];
        match self.auth {
            Open | Wps => return,
            Owe => keys.push("OWE"),
            Psk => {
                keys.push("WPA-PSK");
                if ft && self.wpa >= 2 {
                    keys.push("FT-PSK");
                }
                if mfp {
                    keys.push("WPA-PSK-SHA256");
                }
            }
            Enterprise => {
                keys.push("WPA-EAP");
                if ft && self.wpa >= 2 {
                    keys.push("FT-EAP");
                }
                if mfp {
                    keys.push("WPA-EAP-SHA256");
                }
            }
            Eap192 => {
                keys.push("WPA-EAP-SUITE-B-192");
                if ft {
                    keys.push("FT-EAP-SHA384");
                }
            }
            MixedEap | Eap2 => {
                keys.push("WPA-EAP-SHA256");
                if ft {
                    keys.push("FT-EAP");
                }
                if self.auth == MixedEap {
                    keys.push("WPA-EAP");
                }
            }
            Sae | Transition => {
                keys.push("SAE");
                if self.ext {
                    keys.push("SAE-EXT-KEY");
                }
                if ft {
                    keys.push("FT-SAE");
                    if self.ext {
                        keys.push("FT-SAE-EXT-KEY");
                    }
                }
                if self.auth == Transition {
                    keys.push("WPA-PSK");
                    if mfp {
                        keys.push("WPA-PSK-SHA256");
                    }
                    if ft {
                        keys.push("FT-PSK");
                    }
                }
            }
            Compat => {
                if six {
                    keys.push("SAE");
                    if ft {
                        keys.push("FT-SAE");
                    }
                } else {
                    keys.push("WPA-PSK");
                    if mfp {
                        keys.push("WPA-PSK-SHA256");
                    }
                    if ft {
                        keys.push("FT-PSK");
                    }
                    c.set(
                        "rsn_override_key_mgmt",
                        if ft { "SAE FT-SAE" } else { "SAE" },
                    );
                }
                if self.ext {
                    c.set(
                        "rsn_override_key_mgmt_2",
                        if ft {
                            "SAE-EXT-KEY FT-SAE-EXT-KEY"
                        } else {
                            "SAE-EXT-KEY"
                        },
                    );
                }
            }
        }
        if c.enabled("fils") {
            match self.auth {
                Eap192 => {
                    keys.push("FILS-SHA384");
                    if ft {
                        keys.push("FT-FILS-SHA384");
                    }
                }
                Enterprise | Eap2 | MixedEap => {
                    keys.push("FILS-SHA256");
                    if ft {
                        keys.push("FT-FILS-SHA256");
                    }
                }
                _ => {}
            }
        }
        c.set("wpa_key_mgmt", keys.join(" "));
    }
}
