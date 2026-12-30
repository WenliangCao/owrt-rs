//! A device's kind, guessed from the name it announces, and our own drawing of
//! it. A guess only ever changes the picture: an unknown name keeps a neutral
//! one, and no text claims a model.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Phone,
    Tablet,
    Laptop,
    Desktop,
    Watch,
    Television,
    Console,
    Speaker,
    Camera,
    Printer,
    Storage,
    Router,
    Light,
    Appliance,
    Reader,
    Unknown,
}

/// Lower-case fragments; the first match wins, so the specific ones lead.
const NAMES: [(&str, Kind); 74] = [
    ("ipad", Kind::Tablet),
    ("matepad", Kind::Tablet),
    ("mipad", Kind::Tablet),
    ("mi-pad", Kind::Tablet),
    ("galaxy-tab", Kind::Tablet),
    ("tablet", Kind::Tablet),
    ("平板", Kind::Tablet),
    ("watch", Kind::Watch),
    ("手表", Kind::Watch),
    ("手环", Kind::Watch),
    ("iphone", Kind::Phone),
    ("macbook", Kind::Laptop),
    ("mbp", Kind::Laptop),
    ("thinkpad", Kind::Laptop),
    ("thinkbook", Kind::Laptop),
    ("matebook", Kind::Laptop),
    ("xps", Kind::Laptop),
    ("laptop", Kind::Laptop),
    ("notebook", Kind::Laptop),
    ("笔记本", Kind::Laptop),
    ("imac", Kind::Desktop),
    ("mac-mini", Kind::Desktop),
    ("macmini", Kind::Desktop),
    ("mac-studio", Kind::Desktop),
    ("desktop", Kind::Desktop),
    ("win-", Kind::Desktop),
    ("workstation", Kind::Desktop),
    ("台式", Kind::Desktop),
    ("appletv", Kind::Television),
    ("apple-tv", Kind::Television),
    ("chromecast", Kind::Television),
    ("bravia", Kind::Television),
    ("mitv", Kind::Television),
    ("电视", Kind::Television),
    ("projector", Kind::Television),
    ("投影", Kind::Television),
    ("playstation", Kind::Console),
    ("ps5", Kind::Console),
    ("ps4", Kind::Console),
    ("xbox", Kind::Console),
    ("nintendo", Kind::Console),
    ("switch", Kind::Console),
    ("steamdeck", Kind::Console),
    ("homepod", Kind::Speaker),
    ("sonos", Kind::Speaker),
    ("echo", Kind::Speaker),
    ("speaker", Kind::Speaker),
    ("音箱", Kind::Speaker),
    ("camera", Kind::Camera),
    ("ipcam", Kind::Camera),
    ("摄像", Kind::Camera),
    ("printer", Kind::Printer),
    ("laserjet", Kind::Printer),
    ("epson", Kind::Printer),
    ("brother", Kind::Printer),
    ("打印", Kind::Printer),
    ("synology", Kind::Storage),
    ("diskstation", Kind::Storage),
    ("qnap", Kind::Storage),
    ("truenas", Kind::Storage),
    ("openwrt", Kind::Router),
    ("router", Kind::Router),
    ("yeelight", Kind::Light),
    ("light", Kind::Light),
    ("bulb", Kind::Light),
    ("vacuum", Kind::Appliance),
    ("roborock", Kind::Appliance),
    ("washer", Kind::Appliance),
    ("airpurifier", Kind::Appliance),
    ("esp32", Kind::Appliance),
    ("esp_", Kind::Appliance),
    ("kindle", Kind::Reader),
    ("android", Kind::Phone),
    ("phone", Kind::Phone),
];

/// Short words which only count on their own.
const WORDS: [(&str, Kind); 17] = [
    ("nas", Kind::Storage),
    ("tv", Kind::Television),
    ("pc", Kind::Desktop),
    ("mac", Kind::Desktop),
    ("cam", Kind::Camera),
    ("ap", Kind::Router),
    ("pixel", Kind::Phone),
    ("redmi", Kind::Phone),
    ("xiaomi", Kind::Phone),
    ("huawei", Kind::Phone),
    ("honor", Kind::Phone),
    ("oppo", Kind::Phone),
    ("vivo", Kind::Phone),
    ("oneplus", Kind::Phone),
    ("galaxy", Kind::Phone),
    ("air", Kind::Laptop),
    ("server", Kind::Storage),
];

impl Kind {
    pub fn guess(name: &str, wired: bool) -> Self {
        let name = name.to_lowercase();
        if let Some((_, kind)) = NAMES.iter().find(|(part, _)| name.contains(part)) {
            return *kind;
        }
        for word in name.split(|c: char| !c.is_alphanumeric()) {
            if let Some((_, kind)) = WORDS.iter().find(|(w, _)| *w == word) {
                return *kind;
            }
        }
        if wired && !name.is_empty() {
            Self::Desktop
        } else {
            Self::Unknown
        }
    }

    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Phone => ("Phone", "手机"),
            Self::Tablet => ("Tablet", "平板"),
            Self::Laptop => ("Laptop", "笔记本"),
            Self::Desktop => ("Computer", "电脑"),
            Self::Watch => ("Watch", "手表"),
            Self::Television => ("TV", "电视"),
            Self::Console => ("Game console", "游戏机"),
            Self::Speaker => ("Speaker", "音箱"),
            Self::Camera => ("Camera", "摄像头"),
            Self::Printer => ("Printer", "打印机"),
            Self::Storage => ("Server", "存储与服务器"),
            Self::Router => ("Router", "路由器"),
            Self::Light => ("Light", "灯"),
            Self::Appliance => ("Appliance", "智能家居"),
            Self::Reader => ("Reader", "阅读器"),
            Self::Unknown => ("Other", "其他设备"),
        }
    }

    /// A 40-unit drawing; the shared gradients are in [`DEFS`].
    pub fn art(self) -> String {
        let body = match self {
            Self::Phone => {
                r##"<rect x="11.5" y="3" width="17" height="34" rx="4.2" fill="url(#dk-metal)"/><rect x="12.6" y="4.1" width="14.8" height="31.8" rx="3.2" fill="url(#dk-screen)"/><path d="M12.6 25c5-6 8 3 14.8-5v12.7a3.2 3.2 0 0 1-3.2 3.2h-8.4a3.2 3.2 0 0 1-3.2-3.2z" fill="#fff" opacity=".16"/><rect x="17.2" y="5.7" width="5.6" height="1.7" rx=".85" fill="#0b0e14"/><rect x="16.6" y="33.6" width="6.8" height=".8" rx=".4" fill="#fff" opacity=".7"/>"##
            }
            Self::Tablet => {
                r##"<rect x="3" y="7" width="34" height="26" rx="3.6" fill="url(#dk-metal)"/><rect x="4.4" y="8.4" width="31.2" height="23.2" rx="2.4" fill="url(#dk-violet)"/><path d="M4.4 24c8-9 14 4 31.2-7v12.2a2.4 2.4 0 0 1-2.4 2.4H6.8a2.4 2.4 0 0 1-2.4-2.4z" fill="#fff" opacity=".15"/><rect x="16" y="30" width="8" height=".8" rx=".4" fill="#fff" opacity=".7"/>"##
            }
            Self::Laptop => {
                r##"<rect x="7" y="8" width="26" height="18" rx="2" fill="#1a1f29"/><rect x="8.1" y="9.1" width="23.8" height="15.4" rx="1" fill="url(#dk-screen)"/><path d="M8.1 20c7-6 13 2 23.8-5v8.5a1 1 0 0 1-1 1H9.1a1 1 0 0 1-1-1z" fill="#fff" opacity=".15"/><path d="M3 27h34v1.2a2.6 2.6 0 0 1-2.6 2.6H5.6A2.6 2.6 0 0 1 3 28.2z" fill="url(#dk-metal)"/><path d="M16.5 27h7a1.3 1.3 0 0 1-1.3 1.3h-4.4a1.3 1.3 0 0 1-1.3-1.3z" fill="#6b7480"/>"##
            }
            Self::Desktop => {
                r##"<rect x="4" y="6" width="32" height="21" rx="2.4" fill="#1a1f29"/><rect x="5.3" y="7.3" width="29.4" height="17.4" rx="1.2" fill="url(#dk-screen)"/><path d="M5.3 19c9-7 17 3 29.4-6v10.5a1.2 1.2 0 0 1-1.2 1.2h-27a1.2 1.2 0 0 1-1.2-1.2z" fill="#fff" opacity=".15"/><path d="M17 27h6l.8 5h-7.6z" fill="#98a1ad"/><rect x="12.5" y="32" width="15" height="1.8" rx=".9" fill="url(#dk-metal)"/>"##
            }
            Self::Watch => {
                r##"<path d="M14.5 3h11l1 8h-13zM14.5 37h11l1-8h-13z" fill="#5b6472"/><rect x="11" y="9" width="18" height="22" rx="5.5" fill="url(#dk-metal)"/><rect x="12.5" y="10.5" width="15" height="19" rx="4.2" fill="#0b0e14"/><path d="M20 14.6a5.4 5.4 0 1 1-5.2 6.9" fill="none" stroke="#4ade80" stroke-width="1.7" stroke-linecap="round"/><path d="M20 17.3a2.7 2.7 0 1 1-2.6 3.4" fill="none" stroke="#38bdf8" stroke-width="1.5" stroke-linecap="round"/><rect x="29" y="17" width="1.6" height="5" rx=".8" fill="#98a1ad"/>"##
            }
            Self::Television => {
                r##"<rect x="2.5" y="7" width="35" height="22" rx="1.8" fill="#1a1f29"/><rect x="3.6" y="8.1" width="32.8" height="19.3" rx=".9" fill="url(#dk-dusk)"/><circle cx="28" cy="14" r="2.8" fill="#fff" opacity=".55"/><path d="M3.6 23l8-6 6 4 7-5 11.8 7v3.5a.9.9 0 0 1-.9.9h-31a.9.9 0 0 1-.9-.9z" fill="#0b0e14" opacity=".45"/><path d="M12 29h1.8l-1.6 4h-1.8zM26.2 29H28l1.6 4h-1.8z" fill="#98a1ad"/>"##
            }
            Self::Console => {
                r##"<path d="M11 11.5h18c4.5 0 6.5 5 7.3 11.5.7 5.5-3.8 8.3-7 4.8l-2.6-2.8H13.3l-2.6 2.8c-3.2 3.5-7.7.7-7-4.8C4.5 16.5 6.5 11.5 11 11.5z" fill="url(#dk-metal)"/><path d="M11.8 15.2v5.6M9 18h5.6" stroke="#1a1f29" stroke-width="2" stroke-linecap="round"/><circle cx="26" cy="20" r="1.5" fill="#3b82f6"/><circle cx="29.4" cy="16.8" r="1.5" fill="#ef4444"/><circle cx="16.8" cy="22.6" r="1.7" fill="#4b5563"/><circle cx="23.2" cy="22.6" r="1.7" fill="#4b5563"/>"##
            }
            Self::Speaker => {
                r##"<path d="M9.5 14c0-5 4.5-8 10.5-8s10.5 3 10.5 8v12c0 5-4.5 8-10.5 8S9.5 31 9.5 26z" fill="url(#dk-dark)"/><path d="M11 17h18M10.7 20.5h18.6M10.7 24h18.6M11.5 27.5h17" stroke="#fff" stroke-opacity=".1" stroke-width="1.2"/><ellipse cx="20" cy="10.5" rx="8" ry="3" fill="#0b0e14"/><ellipse cx="20" cy="10.5" rx="4" ry="1.3" fill="url(#dk-dusk)"/>"##
            }
            Self::Camera => {
                r##"<path d="M12 33h16l-2.5-4h-11z" fill="#98a1ad"/><rect x="10" y="5" width="20" height="25" rx="9.5" fill="url(#dk-metal)"/><circle cx="20" cy="15.5" r="7" fill="#0b0e14"/><circle cx="20" cy="15.5" r="4" fill="url(#dk-screen)"/><circle cx="18.5" cy="14" r="1.2" fill="#fff" opacity=".8"/><circle cx="20" cy="26" r="1" fill="#22c55e"/>"##
            }
            Self::Printer => {
                r##"<path d="M11 5h18v10H11z" fill="#f4f6f9"/><path d="M14 8.5h12M14 11.5h8" stroke="#98a1ad" stroke-width="1.2"/><rect x="4.5" y="14" width="31" height="13" rx="3" fill="url(#dk-metal)"/><rect x="9" y="22.5" width="22" height="12" rx="1.2" fill="#f4f6f9"/><path d="M12.5 26.5h15M12.5 30h10" stroke="#98a1ad" stroke-width="1.2"/><circle cx="31" cy="18" r="1.2" fill="#22c55e"/>"##
            }
            Self::Storage => {
                r##"<rect x="8" y="4" width="24" height="32" rx="2.8" fill="url(#dk-dark)"/><g fill="#0b0e14"><rect x="10.5" y="7" width="19" height="7" rx="1.2"/><rect x="10.5" y="15.5" width="19" height="7" rx="1.2"/><rect x="10.5" y="24" width="19" height="7" rx="1.2"/></g><g stroke="#98a1ad" stroke-width="1.1" stroke-linecap="round"><path d="M13 10.5h8M13 19h8M13 27.5h8"/></g><g fill="#22c55e"><circle cx="26.5" cy="10.5" r="1.1"/><circle cx="26.5" cy="19" r="1.1"/><circle cx="26.5" cy="27.5" r="1.1"/></g>"##
            }
            Self::Router => {
                r##"<path d="M9 21L7.5 5M16 21l-.6-16M24 21l.6-16M31 21l1.5-16" stroke="#98a1ad" stroke-width="2" stroke-linecap="round"/><rect x="4" y="20" width="32" height="12" rx="3.5" fill="url(#dk-metal)"/><circle cx="10" cy="26" r="1.2" fill="#38bdf8"/><path d="M15 26h16" stroke="#8a94a2" stroke-width="1.2" stroke-linecap="round"/>"##
            }
            Self::Light => {
                r##"<circle cx="20" cy="17" r="15" fill="#fcd34d" opacity=".16"/><path d="M20 5.5a11 11 0 0 0-6.3 20c1.1.8 1.8 2 1.8 3.3h9c0-1.3.7-2.5 1.8-3.3A11 11 0 0 0 20 5.5z" fill="url(#dk-warm)"/><path d="M15.5 30.5h9M16.5 33h7" stroke="#98a1ad" stroke-width="1.8" stroke-linecap="round"/>"##
            }
            Self::Appliance => {
                r##"<path d="M20 5 5.5 16.5V32a3 3 0 0 0 3 3h23a3 3 0 0 0 3-3V16.5z" fill="url(#dk-metal)"/><path d="M13 22.5a10 10 0 0 1 14 0M15.8 25.6a6 6 0 0 1 8.4 0" stroke="#0284c7" stroke-width="2" fill="none" stroke-linecap="round"/><circle cx="20" cy="29.5" r="1.7" fill="#0284c7"/>"##
            }
            Self::Reader => {
                r##"<rect x="9" y="4" width="22" height="32" rx="2.5" fill="#2a303b"/><rect x="11.5" y="6.5" width="17" height="24" rx=".6" fill="#e9ebe6"/><path d="M14 11h12M14 14.5h12M14 18h12M14 21.5h12M14 25h7" stroke="#8a8f88" stroke-width="1.2"/>"##
            }
            Self::Unknown => {
                r##"<rect x="7" y="7" width="26" height="26" rx="7" fill="url(#dk-dark)"/><circle cx="20" cy="20" r="3" fill="#94a3b8"/><path d="M13.6 13.6a9 9 0 0 0 0 12.8M26.4 13.6a9 9 0 0 1 0 12.8" stroke="#94a3b8" stroke-width="1.9" fill="none" stroke-linecap="round"/>"##
            }
        };
        format!(r#"<svg class="dk-art" viewBox="0 0 40 40" aria-hidden="true">{body}</svg>"#)
    }
}

pub const DEFS: &str = r##"<svg width="0" height="0" style="position:absolute" aria-hidden="true"><defs>
<linearGradient id="dk-metal" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#f3f5f8"/><stop offset="1" stop-color="#aab3bf"/></linearGradient>
<linearGradient id="dk-dark" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#4a5363"/><stop offset="1" stop-color="#222833"/></linearGradient>
<linearGradient id="dk-screen" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#38bdf8"/><stop offset=".55" stop-color="#2563eb"/><stop offset="1" stop-color="#1e2a78"/></linearGradient>
<linearGradient id="dk-violet" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#60a5fa"/><stop offset=".5" stop-color="#7c5cf0"/><stop offset="1" stop-color="#c05ce0"/></linearGradient>
<linearGradient id="dk-dusk" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#4338ca"/><stop offset="1" stop-color="#f0889a"/></linearGradient>
<linearGradient id="dk-warm" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#fef3c7"/><stop offset="1" stop-color="#fbbf24"/></linearGradient>
<linearGradient id="dk-down" x1="0" y1="0" x2="0" y2="1"><stop stop-color="var(--dk-down)" stop-opacity=".42"/><stop offset="1" stop-color="var(--dk-down)" stop-opacity=".02"/></linearGradient>
<linearGradient id="dk-up" x1="0" y1="1" x2="0" y2="0"><stop stop-color="var(--dk-up)" stop-opacity=".42"/><stop offset="1" stop-color="var(--dk-up)" stop-opacity=".02"/></linearGradient>
<linearGradient id="dk-one" x1="0" y1="0" x2="0" y2="1"><stop stop-color="var(--dk-up)" stop-opacity=".16"/><stop offset="1" stop-color="var(--dk-up)" stop-opacity=".01"/></linearGradient>
</defs></svg>"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announced_names_pick_a_picture_and_short_words_need_a_boundary() {
        for (name, wired, kind) in [
            ("iPhone", false, Kind::Phone),
            ("Wens-iPad", false, Kind::Tablet),
            ("Watch", false, Kind::Watch),
            ("MacBook-Pro", false, Kind::Laptop),
            ("home-nas", true, Kind::Storage),
            ("banas", false, Kind::Unknown),
            ("capture", false, Kind::Unknown),
            ("Redmi-K70", false, Kind::Phone),
            ("客厅电视", false, Kind::Television),
            ("DESKTOP-9A3", true, Kind::Desktop),
            ("host7", true, Kind::Desktop),
            ("host7", false, Kind::Unknown),
            ("", true, Kind::Unknown),
        ] {
            assert_eq!(Kind::guess(name, wired), kind, "{name}");
        }
    }

    #[test]
    fn every_picture_uses_only_shared_gradients() {
        for kind in [
            Kind::Phone,
            Kind::Tablet,
            Kind::Laptop,
            Kind::Desktop,
            Kind::Watch,
            Kind::Television,
            Kind::Console,
            Kind::Speaker,
            Kind::Camera,
            Kind::Printer,
            Kind::Storage,
            Kind::Router,
            Kind::Light,
            Kind::Appliance,
            Kind::Reader,
            Kind::Unknown,
        ] {
            let art = kind.art();
            for part in art.split("url(#").skip(1) {
                let id = part.split(')').next().unwrap();
                assert!(DEFS.contains(&format!(r#"id="{id}""#)), "{kind:?} {id}");
            }
        }
    }
}
