//! A form is a fixed projection, not a general (package, section, key)
//! address supplied by the browser. Only the installed choices are writable.
use super::{Source, flag, members, text};
use crate::{bus::string, cgi::Status};
use owrt_ubus::json::Json;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    System,
    Ntp,
    Luci,
}

pub(super) enum Widget<'a> {
    Clock,
    Input(&'static str),
    Notes,
    Flag(bool),
    Choice(Vec<(&'a str, &'a str)>),
    Network,
    Servers,
}

pub(super) struct Field<'a> {
    pub name: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    pub widget: Widget<'a>,
    pub section: Section,
}
impl Field<'_> {
    pub fn key(&self) -> &str {
        self.name.trim_start_matches('_')
    }
    pub fn active(&self, values: &Json) -> bool {
        match self.name {
            "interface" => {
                text(values, "enabled") == Some("1") && text(values, "enable_server") == Some("1")
            }
            "enable_server" | "use_dhcp" | "server" => text(values, "enabled") == Some("1"),
            _ => true,
        }
    }
}

pub(super) struct Tab<'a> {
    pub id: &'static str,
    pub title: &'static str,
    pub fields: Vec<Field<'a>>,
}
pub(super) struct Form<'a> {
    pub data: &'a Source,
    pub id: &'a str,
    pub system: &'a Json,
    pub tabs: Vec<Tab<'a>>,
}

fn options(section: Option<&Json>) -> Vec<(&str, &str)> {
    let mut items: Vec<_> = section
        .into_iter()
        .flat_map(members)
        .filter(|(k, _)| !k.starts_with('.'))
        .filter_map(|(k, v)| Some((k.as_str(), v.as_str()?)))
        .collect();
    items.sort_unstable();
    items
}

impl<'a> Form<'a> {
    pub fn new(data: &'a Source) -> Result<Self, Status> {
        use Widget::*;
        let mut sections = members(&data.system)
            .iter()
            .filter(|(_, v)| text(v, ".type") == Some("system"));
        let (id, system) = sections.next().ok_or(Status::NotFound)?;
        // Do not silently choose a target for an ambiguous package.
        if sections.next().is_some() || data.luci.get("main").is_none() {
            return Err(Status::Unavailable);
        }
        let mut zones: Vec<_> = members(&data.zones)
            .iter()
            .filter(|(_, v)| text(v, "tzstring").is_some())
            .map(|(k, _)| (k.as_str(), k.as_str()))
            .collect();
        zones.sort_unstable();
        zones.insert(0, ("UTC", "UTC"));

        let mut languages = options(data.luci.get("languages"));
        if !languages.iter().any(|(name, _)| *name == "en") {
            languages.push(("en", "English"));
            languages.sort_unstable();
        }
        languages.insert(0, ("auto", "auto"));
        let themes = options(data.luci.get("themes"))
            .into_iter()
            .map(|(name, url)| (url, name))
            .collect();
        let core = |name, title, widget, help| Field {
            name,
            title,
            widget,
            help,
            section: Section::System,
        };
        let mut tabs = vec![
            Tab {
                id: "general",
                title: "General Settings",
                fields: vec![
                    core("_systime", "Local Time", Clock, ""),
                    core("hostname", "Hostname", Input(""), ""),
                    core(
                        "description",
                        "Description",
                        Input(""),
                        "An optional, short description for this device",
                    ),
                    core(
                        "notes",
                        "Notes",
                        Notes,
                        "Optional, free-form notes about this device",
                    ),
                    core("zonename", "Timezone", Choice(zones), ""),
                    core(
                        "clock_timestyle",
                        "Full TimeZone Name",
                        Flag(false),
                        "Unchecked means the timezone offset (E.g. GMT+1) is displayed",
                    ),
                    core(
                        "clock_hourcycle",
                        "Time Format",
                        Choice(vec![
                            ("", "Default"),
                            ("h12", "12-Hour Clock"),
                            ("h23", "24-Hour Clock"),
                        ]),
                        "",
                    ),
                ],
            },
            Tab {
                id: "logging",
                title: "Logging",
                fields: vec![
                    core("log_size", "System log buffer size", Input("128"), "kiB"),
                    core("log_ip", "External system log server", Input("0.0.0.0"), ""),
                    core(
                        "log_port",
                        "External system log server port",
                        Input("514"),
                        "",
                    ),
                    core(
                        "log_proto",
                        "External system log server protocol",
                        Choice(vec![("udp", "UDP"), ("tcp", "TCP")]),
                        "",
                    ),
                    core(
                        "log_file",
                        "Write system log to file",
                        Input("/tmp/system.log"),
                        "",
                    ),
                    core(
                        "conloglevel",
                        "Log output level",
                        Choice(vec![
                            ("8", "Debug"),
                            ("7", "Info"),
                            ("6", "Notice"),
                            ("5", "Warning"),
                            ("4", "Error"),
                            ("3", "Critical"),
                            ("2", "Alert"),
                            ("1", "Emergency"),
                        ]),
                        "Only affects dmesg kernel log",
                    ),
                    core(
                        "cronloglevel",
                        "Cron Log Level",
                        Choice(vec![("7", "Normal"), ("9", "Disabled"), ("5", "Debug")]),
                        "",
                    ),
                ],
            },
        ];
        if flag(&data.features, "sysntpd") {
            let ntp = |name, title, widget, help| Field {
                name,
                title,
                widget,
                help,
                section: Section::Ntp,
            };
            tabs.push(Tab{id:"timesync",title:"Time Synchronization",fields:vec![
                ntp("enabled","Enable NTP client",Flag(false),""),
                ntp("enable_server","Provide NTP server",Flag(false),""),
                ntp("interface","Bind NTP server",Network,"Provide the NTP server to the selected interface or, if unspecified, to all interfaces"),
                ntp("use_dhcp","Use DHCP advertised servers",Flag(true),""),
                ntp("server","NTP server candidates",Servers,"List of upstream NTP server candidates with which to synchronize."),
            ]});
        }
        let ui = |name, title, widget| Field {
            name,
            title,
            widget,
            help: "",
            section: Section::Luci,
        };
        tabs.push(Tab {
            id: "language",
            title: "Language and Style",
            fields: vec![
                ui("_lang", "Language", Choice(languages)),
                ui("_mediaurlbase", "Design", Choice(themes)),
                ui("_tablefilters", "Table Filters", Flag(false)),
            ],
        });
        if flag(&data.features, "zram") {
            tabs.push(Tab {
                id: "zram",
                title: "ZRam Settings",
                fields: vec![
                    core(
                        "zram_size_mb",
                        "ZRam Size",
                        Input("16"),
                        "Size of the ZRam device in megabytes",
                    ),
                    core(
                        "zram_comp_algo",
                        "ZRam Compression Algorithm",
                        Choice(vec![("lzo", "lzo"), ("lz4", "lz4"), ("zstd", "zstd")]),
                        "",
                    ),
                ],
            });
        }
        Ok(Self {
            data,
            id,
            system,
            tabs,
        })
    }

    pub fn fields(&self) -> impl Iterator<Item = &Field<'a>> {
        self.tabs.iter().flat_map(|tab| &tab.fields)
    }
    pub fn section(&self, section: Section) -> Option<&Json> {
        match section {
            Section::System => Some(self.system),
            Section::Ntp => self.data.system.get("ntp"),
            Section::Luci => self.data.luci.get("main"),
        }
    }
    pub fn networks(&self) -> impl Iterator<Item = (&str, &str)> {
        self.data.networks.iter().flat_map(|net| net.bindings())
    }

    // The baseline excludes the running clock and unrelated UCI options.
    // It includes hidden fields so enabling a dependency preserves edits.
    pub fn values(&self) -> Json {
        Json::Object(
            self.fields()
                .filter_map(|f| {
                    let section = self.section(f.section);
                    let current = section.and_then(|s| s.get(f.key()));
                    let value = current.and_then(Json::as_str);
                    let displayed = match &f.widget {
                        Widget::Clock => return None,
                        Widget::Flag(default) => {
                            let checked = if f.name == "enabled" {
                                self.data.daemon == Some(true)
                                    && section.is_some()
                                    && value != Some("0")
                            } else {
                                value.map_or(*default, |s| s == "1")
                            };
                            string(if checked { "1" } else { "0" })
                        }
                        Widget::Servers => match current {
                            Some(Json::Array(items)) => Json::Array(items.clone()),
                            Some(Json::Str(s)) => Json::Array(vec![string(s)]),
                            _ => Json::Array(vec![]),
                        },
                        Widget::Choice(options) => {
                            let selected = value
                                .filter(|v| options.iter().any(|(n, _)| n == v))
                                .or_else(|| options.first().map(|(n, _)| *n));
                            string(selected.unwrap_or(""))
                        }
                        _ => string(value.unwrap_or("")),
                    };
                    Some((f.name.into(), displayed))
                })
                .collect(),
        )
    }
}
