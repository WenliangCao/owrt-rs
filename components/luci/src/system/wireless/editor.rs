//! The device and interface are edited together but have separate UCI
//! identities. In particular an Add is not a half-created UCI section.
mod save;
use super::super::{
    control::{Control, Field, Renderer, field},
    values,
};
use super::{
    Call, Config, Json, Page, Session, State, Status, display, escape, object,
    options::{Catalog, Context, Tab},
    string, text,
};
use crate::overview::num;
pub(super) use save::plan;
use std::fmt::Write as _;

struct Subject<'a> {
    radio: &'a str,
    device: &'a Json,
    iface: Option<(&'a str, &'a Json)>,
}

impl<'a> Subject<'a> {
    fn find(cfg: &'a Config, id: &str, add: bool) -> Result<Self, Status> {
        let iface = if add { None } else { Some(cfg.interface(id)?) };
        let device = match iface {
            Some((_, row)) => text(row, "device").ok_or(Status::Bad)?,
            None => id,
        };
        let (radio, device) = cfg.device(device)?;
        Ok(Self {
            radio,
            device,
            iface,
        })
    }
    fn open<T>(
        &self,
        cfg: &Config,
        state: &State,
        with: impl FnOnce(Context) -> Result<T, Status>,
    ) -> Result<T, Status> {
        let radios = state.radios(&cfg.wifi);
        let radio = radios
            .iter()
            .find(|r| r.id == self.radio)
            .ok_or(Status::Bad)?;
        let (preview, id, row);
        let net = if let Some((sid, _)) = self.iface {
            radio.nets.iter().find(|n| n.id == sid).ok_or(Status::Bad)?
        } else {
            id = cfg.next_name()?;
            row = object([
                ("device", string(self.radio)),
                ("mode", string("ap")),
                ("ssid", string("OpenWrt")),
                ("encryption", string("none")),
            ]);
            preview = radio.preview(&id, &row);
            &preview
        };
        with(Context {
            cfg,
            state,
            radio,
            net,
        })
    }
}

fn projected(row: &Json) -> Json {
    let Json::Object(mut items) = row.clone() else {
        return Json::Null;
    };
    let mut set = |name: &str, val: &str| {
        items.retain(|(k, _)| k != name);
        items.push((name.into(), string(val)));
    };
    if let Some(mode @ ("ap" | "sta")) = text(row, "mode")
        && text(row, "wds").is_some_and(|v| !v.is_empty())
    {
        set("mode", &format!("{mode}-wds"));
    }
    let raw = text(row, "encryption").unwrap_or("none");
    let (enc, cipher) = raw.split_once('+').unwrap_or((raw, "auto"));
    set("encryption", if enc == "wep" { "wep-open" } else { enc });
    set(
        "cipher",
        match cipher {
            "aes" => "ccmp",
            "tkip+aes" | "aes+tkip" | "ccmp+tkip" => "tkip+ccmp",
            v => v,
        },
    );
    if let Some(key) = text(row, "key") {
        if matches!(key, "1" | "2" | "3" | "4") {
            set("_wep_key", key)
        } else if matches!(
            enc,
            "psk" | "psk2" | "psk-mixed" | "sae" | "sae-mixed" | "sae-compat"
        ) {
            set("_wpa_key", key)
        }
    }
    for k in ["key1", "key2", "key3", "key4"] {
        if let Some(value) = text(row, k).and_then(|s| s.strip_prefix("s:")) {
            set(k, value)
        }
    }
    if let Some(value) = values(row, "transition_disable").first() {
        set(
            "transition_disable",
            if matches!(*value, "off" | "0") {
                "0"
            } else {
                "1"
            },
        );
    }
    Json::Object(items)
}

struct Dialog<'a> {
    renderer: Renderer<'a>,
    ctx: Context<'a>,
    catalog: Catalog,
    add: bool,
}

impl Dialog<'_> {
    fn power(&self, out: &mut String, f: &Field) {
        let r = &self.renderer;
        let p = r.page;
        let id = self.ctx.radio.id;
        let info = self.ctx.net.info();
        let current = num(info, "txpower");
        let offset = num(info, "txpower_offset").unwrap_or_default();
        let power = current.map_or_else(
            || format!("<em>{}</em>", p.t("unknown")),
            |n| format!("{n} dBm"),
        );
        let extra = if offset != 0 {
            format!(
                " + {offset} dB offset = {} dBm",
                current.map_or_else(|| "?".into(), |n| (n + offset).to_string())
            )
        } else {
            String::new()
        };
        let _ = write!(
            out,
            r#"<div class="cbi-value" id="cbi-wireless-{id}-txpower" data-name="txpower" data-field="cbid.wireless.{id}.txpower"><label class="cbi-value-title" for="widget.cbid.wireless.{id}.txpower">{}</label><div class="cbi-value-field"><div id="cbid.wireless.{id}.txpower"><select id="widget.cbid.wireless.{id}.txpower" class="cbi-input-select" style="width:auto"{}>"#,
            r.tr(&f.title),
            r.disabled
        );
        if let Control::Select(options) = &f.kind {
            for (value, title) in options {
                let selected = if text(self.ctx.radio.cfg, "txpower").unwrap_or("") == value {
                    " selected"
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    r#"<option value="{}"{selected}>{title}</option>"#,
                    escape(value)
                );
            }
        }
        // Preserve all three text runs preceding the power value. Joining
        // the translated label and separators shifts the italic unknown marker.
        let _ = write!(
            out,
            r#"</select><span> - <!---->{}<!---->: <span>{power}</span>{extra}</span></div><div class="cbi-value-description">{}</div></div></div>"#,
            p.t("Current power"),
            f.help
        );
    }

    fn status(&self, out: &mut String) {
        let p = self.renderer.page;
        let d = self.renderer.disabled;
        let id = self.ctx.radio.id;
        let net = self.ctx.net;
        let (style, status, button) = if net.disabled {
            ("apply", "Wireless network is disabled", "Enable")
        } else {
            ("reset", "Wireless network is enabled", "Disable")
        };
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="_wifistat_modal"><label class="cbi-value-title">{}</label><div class="cbi-value-field"><output for="cbid.wireless.{id}._wifistat_modal">{}</output><input type="hidden"></div></div><div class="cbi-value" data-name="_toggle"><label class="cbi-value-title">{}</label><div class="cbi-value-field"><output for="cbid.wireless.{id}._toggle"><button class="cbi-button cbi-button-{style}" data-op="toggle"{d}>{}</button></output><input type="hidden"></div></div><div class="cbi-value" data-name="_freq"><label class="cbi-value-title"><br>{}</label><div class="cbi-value-field">"#,
            p.t("Status"),
            display::modal(p, net),
            p.t(status),
            p.t(button),
            p.t("Operating frequency")
        );
        self.catalog.spectrum.render(out, p, self.ctx.radio.cfg, d);
        let _=write!(out,r#"<div class="cbi-value-description">{}</div></div></div>"#,p.t("Some channels may be restricted to Indoor Only use by your Regulatory Domain. Make sure to follow this advice if a channel is reported as such."));
    }

    fn section(&self, out: &mut String, device: bool) {
        let r = &self.renderer;
        let p = r.page;
        let view;
        let (role, title, id, row, tabs): (_, _, _, _, &[Tab]) = if device {
            (
                "radio",
                "Device Configuration",
                self.ctx.radio.id,
                self.ctx.radio.cfg,
                &self.catalog.radio,
            )
        } else {
            view = projected(self.ctx.net.cfg);
            (
                "interface",
                "Interface Configuration",
                self.ctx.net.id,
                &view,
                &self.catalog.interface,
            )
        };
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-role="{role}" data-widget="CBI.ContainerValue"><div class="cbi-section"><h3>{}</h3><ul class="cbi-tabmenu">"#,
            p.t(title)
        );
        for tab in tabs {
            let class = if tab.name == "general" {
                "cbi-tab"
            } else {
                "cbi-tab-disabled"
            };
            let _ = write!(
                out,
                r##"<li class="{class}" data-tab="{}"><a href="#">{}</a></li>"##,
                tab.name,
                p.t(tab.title)
            );
        }
        let _ = write!(
            out,
            r#"</ul><div id="cbi-wireless-{id}" class="cbi-section-node cbi-section-node-tabbed" data-section-id="{id}" data-initialized="true">"#
        );
        for tab in tabs {
            let _ = write!(
                out,
                r#"<div id="container.wireless.{id}.{}" data-tab="{}" data-tab-title="{}" data-tab-active="{}">"#,
                tab.name,
                tab.name,
                p.t(tab.title),
                tab.name == "general"
            );
            if tab.name == "roaming" {
                let _=write!(out,r#"<div class="cbi-tab-descr">{}</div>"#,p.t("Settings for assisting wireless clients in roaming between multiple APs: 802.11r, 802.11k and 802.11v"));
            }
            if device && tab.name == "general" {
                self.status(out)
            }
            for f in &tab.fields {
                if f.key == "txpower" {
                    self.power(out, f)
                } else {
                    r.render_option(out, "wireless", id, row, f)
                }
                if f.key == "cipher" {
                    let _ = write!(
                        out,
                        r#"<div class="cbi-value" data-name="_qrops"><label class="cbi-value-title">{}</label><div class="cbi-value-field"><output><button class="btn qr-code" style="display:inline-flex;align-items:center;gap:.5em" data-op="qr">{}</button></output><input type="hidden"><div class="cbi-value-description">{}</div></div></div>"#,
                        p.t("QR Code"),
                        p.t("Generate QR…"),
                        p.t(
                            "SSID and passwords with URIencoded sequences (e.g. %20) may not work."
                        )
                    );
                }
            }
            out.push_str("</div>");
        }
        out.push_str("</div></div></div>");
    }

    fn render(&self) -> String {
        let r = &self.renderer;
        let p = r.page;
        let net = self.ctx.net;
        let (op, target, title) = if self.add {
            ("add", net.radio, p.t("Edit wireless network"))
        } else {
            let name = net.ssid().filter(|v| !v.is_empty()).unwrap_or_else(|| {
                if net.bssid().is_empty() {
                    net.id
                } else {
                    net.bssid()
                }
            });
            (
                "edit",
                net.id,
                format!(
                    "{}: {} \"{}\" ({})",
                    p.t("Wireless Network"),
                    p.t(net.display_mode()),
                    escape(name),
                    escape(&net.ifname)
                ),
            )
        };
        // A configured value is authoritative, even if equal to the default
        // of the current encryption mode. Only an untouched, absent value tracks it.
        let pmf = if net.cfg.get("ieee80211w").is_none() {
            " data-auto-pmf"
        } else {
            ""
        };
        let mut out = format!(
            r#"<div role="dialog" aria-modal="true" class="modal cbi-modal wireless-edit" data-edit="{target}" data-command="{op}" data-ca="{}"{pmf}><h4>{title}<span hidden data-qr> » {}</span></h4><div id="cbi-wireless" class="cbi-map"><div class="cbi-section"><div class="cbi-section-node" data-section-id="{}">"#,
            self.catalog.support.bundle(),
            p.t("Generate WiFi QR…"),
            net.id
        );
        self.section(&mut out, true);
        self.section(&mut out, false);
        let _ = write!(
            out,
            r#"</div></div></div><div class="button-row"><button class="btn cbi-button" data-op="dismiss">{}</button> <button class="btn cbi-button cbi-button-positive important" data-op="store"{}>{}</button></div><template data-qr><div id="cbi-json" class="cbi-map wireless-qr"><div class="cbi-map-descr">{}</div><div class="cbi-section"><div id="cbi-json-qrcode" class="cbi-section-node" data-section-id="qrcode">"#,
            p.t("Dismiss"),
            r.disabled,
            p.t("Save"),
            p.t("Scan this QR code with the client device.")
        );
        let ecc = field(
            "ecc",
            "QR Error Correction Code Level",
            Control::Select(r.options(&[
                ("L", "Low"),
                ("M", "Medium"),
                ("Q", "Quartile"),
                ("H", "High"),
            ])),
        );
        Renderer {
            page: p,
            disabled: "",
        }
        .render_option(&mut out, "json", "qrcode", &Json::Null, &ecc);
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="output"><div class="qr-code-display" style="display:flex;flex-wrap:wrap;align-items:center;gap:.5em"><div class="qr-code"></div><pre class="wifi-qr-code-content" style="flex:1;overflow:auto;word-break:break-all" data-op="qr-copy"></pre></div></div></div></div></div><div class="right wireless-qr"><button class="btn" data-op="qr-back">{}</button></div></template></div>"#,
            p.t("Back to settings")
        );
        out
    }
}

pub(super) fn dialog(
    p: &Page,
    bus: &mut impl Call,
    s: &Session,
    cfg: &Config,
    id: &str,
    add: bool,
    write: bool,
) -> Result<String, Status> {
    let subject = Subject::find(cfg, id, add)?;
    subject.open(cfg, &State::for_editor(bus, s), |ctx| {
        if ctx.net.up && ctx.net.active_mode() == "Client" {
            super::stations::associated(bus, s, ctx.net);
        }
        let renderer = Renderer {
            page: p,
            disabled: if write { "" } else { " disabled" },
        };
        let catalog = ctx.load(&renderer, bus, s, true)?;
        Ok(Dialog {
            renderer,
            ctx,
            catalog,
            add,
        }
        .render())
    })
}
