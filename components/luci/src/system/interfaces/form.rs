//! Only a projected option can reach a UCI write. Labels, visible
//! controls and values share the same description of each field.
use super::super::render::{description, dropdown_end, dynlist_with_hint, item};
use super::{Call, Json, Live, Packages, Page, Session, escape, flag, string, text};
use std::fmt::Write as _;

pub(super) struct Form<'a> {
    pub cfg: &'a Packages,
    pub live: &'a Live,
    pub page: &'a Page<'a>,
    pub disabled: &'static str,
    pub available: Available,
}

pub(super) struct Available {
    pub features: Json,
    pub tables: Vec<(String, u32)>,
    pub modems: Options,
}

impl Available {
    pub fn read(bus: &mut impl Call, s: &Session, modems: bool) -> Self {
        let features = s
            .invoke(bus, "luci", "getFeatures", [])
            .unwrap_or(Json::Null);
        let tables = super::super::routing::table_names(bus, s);
        let mut names = Options::new();
        if modems {
            for path in ["/dev/", "/dev/tts/"] {
                if !s.has(bus, "file", path, "list") {
                    continue;
                }
                let Ok(reply) = s.invoke(bus, "file", "list", [("path", string(path))]) else {
                    continue;
                };
                let list = reply
                    .get("entries")
                    .and_then(Json::as_array)
                    .unwrap_or_default();
                for name in list.iter().filter_map(|v| text(v, "name")) {
                    if (name.strip_prefix("tty").is_some_and(|tail| {
                        tail.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                    }) || name.starts_with("cdc-wdm")
                        || !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()))
                        && !name.contains('/')
                        && !name.chars().any(char::is_control)
                    {
                        let id = format!("{path}{name}");
                        names.push((id.clone(), escape(&id)));
                    }
                }
            }
            names.sort_unstable();
        }
        Self {
            features,
            tables,
            modems: names,
        }
    }

    pub fn has(&self, key: &str) -> bool {
        flag(&self.features, key) || matches!(self.features.get(key), Some(Json::Object(_)))
    }
}

pub(super) type Options = Vec<(String, String)>;

pub(super) enum Control {
    Text,
    Password,
    Flag,
    Select(Options),
    Combo(Options),
    Rich(Options),
    Multi(Options),
    Choices(Options),
    Device(Options),
    Ports(Options),
    Auto(Option<bool>),
    List,
    Address(Option<u8>),
}

impl Control {
    fn widget(&self) -> &'static str {
        match self {
            Self::Select(_) => "ListValue",
            Self::Flag => "FlagValue",
            Self::Device(_) | Self::Ports(_) => "DeviceSelect",
            Self::Auto(_) => "ListValue",
            Self::List | Self::Choices(_) => "DynamicList",
            Self::Rich(_) | Self::Multi(_) => "RichListValue",
            _ => "Value",
        }
    }
}

pub(super) struct Field {
    pub key: &'static str,
    pub title: String,
    pub help: String,
    pub hint: String,
    pub default: String,
    pub kind: Control,
    pub immutable: bool,
}

impl Field {
    pub fn help(mut self, help: String) -> Self {
        self.help = help;
        self
    }
    pub fn hint(mut self, hint: &str) -> Self {
        self.hint = hint.to_owned();
        self
    }
    pub fn default(mut self, value: &str) -> Self {
        self.default = value.to_owned();
        self
    }
}

pub(super) fn field(key: &'static str, title: &str, kind: Control) -> Field {
    Field {
        key,
        title: title.to_owned(),
        help: String::new(),
        hint: String::new(),
        default: String::new(),
        kind,
        immutable: false,
    }
}

pub(super) fn name(key: &str) -> &str {
    match key {
        "_net_device" | "_modem_device" => "device",
        "ppp_ipv6" => "ipv6",
        "name_simple" | "name_complex" => "name",
        "ifname_single" => "ifname",
        "ifname_multi-bridge" | "ifname_multi-bond" => "ports",
        "_net_device_primary" => "primary",
        "_ra_pio_flags" => "dhcpv6_pd_preferred",
        _ => key,
    }
}

impl Form<'_> {
    pub fn tr(&self, title: &str) -> String {
        description(self.page.lang.tr(title))
    }
    pub fn options(&self, entries: &[(&str, &str)]) -> Options {
        entries
            .iter()
            .map(|(v, label)| (v.to_string(), self.tr(label)))
            .collect()
    }

    pub fn render_field(&self, out: &mut String, sid: &str, row: &Json, f: &Field) {
        self.render_option(out, "network", sid, row, f)
    }
    pub fn render_option(&self, out: &mut String, package: &str, sid: &str, row: &Json, f: &Field) {
        let key = f.key;
        let id = format!("cbid.{package}.{sid}.{key}");
        let d = if f.immutable {
            " disabled"
        } else {
            self.disabled
        };
        let raw = row.get(name(key));
        let val = text(row, name(key)).unwrap_or(&f.default);
        let _ = write!(
            out,
            r#"<div class="cbi-value" id="cbi-{package}-{sid}-{key}" data-field="{id}" data-name="{key}" data-widget="CBI.{}"><label class="cbi-value-title" for="widget.{id}">{}</label><div class="cbi-value-field">"#,
            f.kind.widget(),
            self.tr(&f.title)
        );
        match &f.kind {
            Control::Text | Control::Address(_) | Control::Password => {
                let password = matches!(f.kind, Control::Password);
                let kind = if password { "password" } else { "text" };
                let _ = write!(out, r#"<div id="{id}">"#);
                if password {
                    out.push_str(r#"<div class="control-group">"#)
                }
                let _ = write!(
                    out,
                    r#"<input id="widget.{id}" type="{kind}" class="cbi-input-{kind}" placeholder="{}" value="{}"{d}>"#,
                    escape(&f.hint),
                    escape(val)
                );
                if password {
                    let label = self.page.t("Reveal/hide password");
                    let _ = write!(
                        out,
                        r#"<button class="cbi-button cbi-button-neutral" title="{label}" aria-label="{label}" data-op="show-password">∗</button></div>"#
                    );
                } else if let Control::Address(prefix) = f.kind {
                    let label = self.page.t("Switch to CIDR list notation");
                    let prefix = prefix.map(|n| n.to_string()).unwrap_or_default();
                    let _ = write!(
                        out,
                        r#"<button class="cbi-button cbi-button-neutral" title="{label}" aria-label="{label}" data-op="cidr" data-initial-mask="{prefix}"{d}>…</button><template>"#
                    );
                    dynlist_with_hint(out, &id, d, None, "");
                    out.push_str("</template>");
                }
                out.push_str("</div>");
            }
            Control::Flag => {
                let check = if val == "1" { " checked" } else { "" };
                let configured = if raw.is_some() {
                    " data-configured"
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    r#"<div id="{id}" class="cbi-checkbox"><input type="checkbox" id="cb-{package}-{sid}-{key}" value="1" data-widget-id="widget.{id}"{d}{check}{configured}><label for="cb-{package}-{sid}-{key}"></label></div>"#
                );
            }
            Control::List => dynlist_with_hint(out, &id, d, raw, &f.hint),
            Control::Auto(mode) => {
                let (default, label) = match mode {
                    None => ("", "automatic"),
                    Some(true) => ("1", "automatic (enabled)"),
                    Some(false) => ("0", "automatic (disabled)"),
                };
                let _ = write!(
                    out,
                    r#"<div id="{id}"><select id="widget.{id}" class="cbi-input-select"{d}>"#
                );
                for (k, label) in [(default, label), ("0!", "disabled"), ("1!", "enabled")] {
                    let selected = if k.strip_suffix('!') == Some(val) {
                        " selected"
                    } else {
                        ""
                    };
                    let _ = write!(
                        out,
                        r#"<option value="{k}"{selected}>{}</option>"#,
                        self.page.t(label)
                    );
                }
                out.push_str("</select></div>");
            }
            Control::Select(options) => {
                let _ = write!(
                    out,
                    r#"<div id="{id}"><select id="widget.{id}" class="cbi-input-select"{d}>"#
                );
                for (k, label) in options {
                    let active = if k == val { " selected" } else { "" };
                    let _ = write!(
                        out,
                        r#"<option value="{}"{active}>{label}</option>"#,
                        escape(k)
                    );
                }
                out.push_str("</select></div>");
            }
            Control::Choices(options) => {
                let _ = write!(out, r#"<div id="{id}" class="cbi-dynlist"{d}>"#);
                for raw in super::super::values(row, name(key)) {
                    let label = options
                        .iter()
                        .find(|(v, _)| v == raw)
                        .map_or_else(|| escape(raw), |(_, v)| v.clone());
                    let _ = write!(
                        out,
                        r#"<div class="item" tabindex="0" draggable="true"><span>{label}</span><input type="hidden" value="{}"></div>"#,
                        escape(raw)
                    );
                }
                let _ = write!(
                    out,
                    r#"<div class="add-item control-group"><div id="{id}" class="cbi-dropdown" optional tabindex="0"{d}><ul tabindex="-1"><li placeholder selected display="0">{}</li>"#,
                    self.page.t("-- Please choose --")
                );
                for (k, label) in options {
                    item(out, k, "", label);
                }
                let _ = write!(
                    out,
                    r#"<li data-value="-" unselectable><input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{d}></li>"#,
                    self.page.t("-- custom --")
                );
                dropdown_end(out, "");
                out.push_str("</div></div>");
            }
            Control::Multi(options) => {
                let selected = if key == "_ra_pio_flags" {
                    if text(row, "dhcpv6_pd_preferred").is_some_and(|s| !s.is_empty()) {
                        vec!["pd"]
                    } else {
                        vec![]
                    }
                } else {
                    let v = super::super::values(row, key);
                    if v.is_empty() && key == "ra_flags" {
                        vec!["other-config"]
                    } else {
                        v
                    }
                };
                let placeholder = self.page.t("none");
                let _ = write!(
                    out,
                    r#"<div id="{id}" class="cbi-dropdown" multiple optional tabindex="0" data-bounded data-empty="{placeholder}" data-plain{d}><ul tabindex="-1">"#
                );
                for (k, label) in options {
                    let selected = if selected.contains(&k.as_str()) {
                        " selected"
                    } else {
                        ""
                    };
                    let _ = write!(
                        out,
                        r#"<li data-value="{}"{selected}><form><input type="checkbox" tabindex="-1"></form><label>{label}</label></li>"#,
                        escape(k)
                    );
                }
                dropdown_end(out, "");
            }
            Control::Ports(options) => {
                let selected = super::super::values(row, "ports");
                let _ = write!(
                    out,
                    r#"<div id="{id}" class="cbi-dropdown" multiple optional tabindex="0" data-absent="{}" data-custom="{}" data-empty="{}"{d}><ul tabindex="-1">"#,
                    self.page.t("Absent Interface"),
                    self.page.t("Custom Interface"),
                    self.page.t("unspecified")
                );
                for (k, label) in options {
                    let selected = if selected.contains(&k.as_str()) {
                        " selected"
                    } else {
                        ""
                    };
                    let _ = write!(
                        out,
                        r#"<li data-value="{}"{selected}><form><input type="checkbox" tabindex="-1"></form><label>{label}</label></li>"#,
                        escape(k)
                    );
                }
                let _ = write!(
                    out,
                    r#"<li data-value="-" unselectable><form><input type="checkbox" tabindex="-1"></form><label><input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{d}></label></li>"#,
                    self.page.t("-- custom --")
                );
                dropdown_end(out, "");
            }
            Control::Rich(options) => {
                let optional = if package == "dhcp" { " optional" } else { "" };
                let _ = write!(
                    out,
                    r#"<div id="{id}" class="cbi-dropdown" data-bounded tabindex="0"{optional}{d}><ul tabindex="-1">"#
                );
                for (k, label) in options {
                    item(out, k, val, label);
                }
                dropdown_end(out, val);
            }
            Control::Device(options) | Control::Combo(options) => {
                let device = matches!(f.kind, Control::Device(_));
                let required = matches!(key, "name_simple" | "ifname_single");
                let optional = if required {
                    if options.is_empty() {
                        " data-mandatory"
                    } else {
                        " data-mandatory data-bounded"
                    }
                } else {
                    " optional"
                };
                let kind = if device {
                    format!(
                        r#" data-absent="{}" data-custom="{}""#,
                        self.page.t("Absent Interface"),
                        self.page.t("Custom Interface")
                    )
                } else {
                    String::new()
                };
                let _ = write!(
                    out,
                    r#"<div id="{id}" class="cbi-dropdown"{optional} tabindex="0"{kind}{d}><ul tabindex="-1">"#
                );
                if !required && !options.iter().any(|(v, _)| v.is_empty()) {
                    let hint = if f.hint.is_empty() {
                        self.page.t("unspecified")
                    } else {
                        escape(&f.hint)
                    };
                    let _ = write!(out, r#"<li placeholder><em>{hint}</em></li>"#);
                }
                for (k, label) in options {
                    item(out, k, val, label);
                }
                if !val.is_empty() && !options.iter().any(|(k, _)| k == val) {
                    item(out, val, val, &escape(val));
                }
                let _ = write!(
                    out,
                    r#"<li data-value="-" unselectable><input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{d}></li>"#,
                    self.page.t("-- custom --")
                );
                dropdown_end(out, val);
            }
        }
        if !f.help.is_empty() {
            let _ = write!(
                out,
                r#"<div class="cbi-value-description">{}</div>"#,
                f.help
            );
        }
        out.push_str("</div></div>");
    }

    pub fn panel(
        &self,
        sid: &str,
        heading: &str,
        kind: &str,
        tabs: &[(&str, &str, String)],
    ) -> String {
        let mut out = format!(
            r#"<div class="modal cbi-modal interface-modal" data-kind="{kind}" data-edit="{sid}" role="dialog" aria-modal="true"><h4>{heading}</h4><div id="cbi-network" class="cbi-map"><div class="cbi-section"><ul class="cbi-tabmenu">"#
        );
        for (i, (tab, title, _)) in tabs.iter().enumerate() {
            let class = if i == 0 {
                "cbi-tab"
            } else {
                "cbi-tab-disabled"
            };
            let _ = write!(
                out,
                r##"<li class="{class}" data-tab="{tab}"><a href="#">{}</a></li>"##,
                self.page.t(title)
            );
        }
        let _ = write!(
            out,
            r#"</ul><div id="cbi-network-{sid}" class="cbi-section-node cbi-section-node-tabbed" data-section-id="{sid}" data-initialized="true">"#
        );
        for (i, (tab, title, body)) in tabs.iter().enumerate() {
            let active = if i == 0 {
                r#" data-tab-active="true""#
            } else {
                ""
            };
            let _ = write!(
                out,
                r#"<div id="container.network.{sid}.{tab}" data-tab="{tab}" data-tab-title="{}"{active}>{body}</div>"#,
                self.page.t(title)
            );
        }
        let _ = write!(
            out,
            r#"</div></div></div><div class="button-row"><button class="btn cbi-button" data-op="dismiss">{}</button> <button class="btn cbi-button cbi-button-positive important" data-op="save"{}>{}</button></div></div>"#,
            self.page.t("Dismiss"),
            self.disabled,
            self.page.t("Save")
        );
        out
    }
}

impl Field {
    pub fn parse(&self, row: &Json) -> Result<Option<Json>, super::Status> {
        self.parse_with(row, super::super::check::interfaces::problem)
    }
    pub fn parse_with(
        &self,
        row: &Json,
        problem: impl Fn(&str, &str) -> Option<&'static str>,
    ) -> Result<Option<Json>, super::Status> {
        use super::Status::Bad;
        let value = row.get(self.key).ok_or(Bad)?;
        let list = matches!(
            self.kind,
            Control::List | Control::Choices(_) | Control::Multi(_) | Control::Ports(_)
        );
        if let Json::Array(raw) = value {
            if !list && !matches!(self.kind, Control::Address(_)) {
                return Err(Bad);
            }
            let syntax = if self.key == "ipaddr" {
                "cidr"
            } else {
                self.key
            };
            for item in raw {
                let entry = item.as_str().ok_or(Bad)?;
                if let Control::Multi(choices) = &self.kind
                    && !choices.iter().any(|(k, _)| k == entry)
                {
                    return Err(Bad);
                }
                if entry.is_empty() || problem(syntax, entry).is_some() {
                    return Err(Bad);
                }
            }
            return Ok((!raw.is_empty()).then(|| value.clone()));
        }
        let raw = value.as_str().ok_or(Bad)?;
        if list {
            return Err(Bad);
        }
        match &self.kind {
            Control::Auto(_) => {
                return match raw {
                    "" | "0" | "1" => Ok(None),
                    "0!" => Ok(Some(string("0"))),
                    "1!" => Ok(Some(string("1"))),
                    _ => Err(Bad),
                };
            }
            Control::Flag => {
                if !matches!(raw, "0" | "1") {
                    return Err(Bad);
                }
                let default = if self.default.is_empty() {
                    "0"
                } else {
                    &self.default
                };
                return Ok((self.key == "norelease" || raw != default).then(|| string(raw)));
            }
            Control::Select(options) | Control::Rich(options)
                if !options.iter().any(|(v, _)| v == raw) =>
            {
                return Err(Bad);
            }
            _ => {}
        }
        if problem(self.key, raw).is_some() {
            return Err(Bad);
        }
        Ok((!raw.is_empty()).then(|| string(raw)))
    }
}
