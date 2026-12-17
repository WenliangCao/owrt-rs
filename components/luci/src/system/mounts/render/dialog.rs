//! Two inert templates, never one full device menu per row. Device labels
//! are plain text; only fixed localized descriptions can contain markup.
use super::{
    Kind, OPTIONS_HINT, TARGET_HINT, View, description, dropdown_end, escape, flash, members,
    shown, text,
};
use std::fmt::Write as _;

impl View<'_> {
    fn menu(&self, out: &mut String, kind: Kind, key: &str) {
        let p = self.p;
        let disabled = self.disabled;
        let _ = write!(
            out,
            r#"<div class="cbi-dropdown" optional tabindex="0"{disabled}><ul tabindex="-1">"#
        );
        if key == "target" {
            let _ = write!(
                out,
                r#"<li placeholder>{}</li><li data-value="/">{}</li><li data-value="/overlay">{}</li>"#,
                p.t("-- Please choose --"),
                p.t("Use as root filesystem (/)"),
                p.t("Use as external overlay (/overlay)")
            );
        } else {
            if key == "device" {
                let _ = write!(
                    out,
                    r#"<li placeholder><em>{}</em></li>"#,
                    p.t("unspecified")
                );
            } else {
                let _ = write!(
                    out,
                    r#"<li data-value="">{}</li>"#,
                    p.t(if key == "uuid" {
                        "-- match by uuid --"
                    } else {
                        "-- match by label --"
                    })
                );
            }
            let mut devices = members(self.devices).iter().collect::<Vec<_>>();
            devices.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            let mut seen = std::collections::BTreeSet::new();
            for (_, dev) in devices {
                let Some(path) = text(dev, "dev") else {
                    continue;
                };
                if kind == Kind::Swap && flash(path) {
                    continue;
                }
                let Some(v) = text(dev, if key == "device" { "dev" } else { key })
                    .filter(|v| !v.is_empty() && seen.insert(*v))
                else {
                    continue;
                };
                let _ = write!(
                    out,
                    r#"<li data-value="{}">{}</li>"#,
                    escape(v),
                    shown(dev, (key != "device").then_some(v))
                );
            }
        }
        let _ = write!(
            out,
            r#"<li data-value="-" unselectable><input type="text" class="create-item-input" placeholder="{}" inputmode="text" enterkeyhint="done"{disabled}></li>"#,
            p.t("-- custom --")
        );
        dropdown_end(out, "");
    }

    fn field(&self, out: &mut String, kind: Kind, key: &str, title: &str, hint: &str) {
        let p = self.p;
        let disabled = self.disabled;
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="{key}"><label class="cbi-value-title">{}</label><div class="cbi-value-field">"#,
            p.t(title)
        );
        match key {
            "enabled" => self.flag(out, "mount-dialog-enabled", key, ""),
            "fstype" => {
                let _ = write!(
                    out,
                    r#"<div><select class="cbi-input-select"{disabled}><option value="">auto</option>"#
                );
                for fs in self.fs {
                    let fs = escape(fs);
                    let _ = write!(out, r#"<option value="{fs}">{fs}</option>"#);
                }
                out.push_str("</select></div>");
            }
            "options" => {
                let _ = write!(
                    out,
                    r#"<div><input type="text" class="cbi-input-text" placeholder="defaults"{disabled}></div>"#
                );
            }
            "__notice" => {
                // Installed explanatory copy. No command interpretation.
                let _=write!(out,r#"<output><p>{}</p><pre>mkdir -p /tmp/introot
mkdir -p /tmp/extroot
mount --bind / /tmp/introot
mount /dev/sda1 /tmp/extroot
tar -C /tmp/introot -cvf - . | tar -C /tmp/extroot -xf -
umount /tmp/introot
umount /tmp/extroot
</pre></output>"#,p.t("Make sure to clone the root filesystem using something like the commands below:"));
            }
            _ => self.menu(out, kind, key),
        }
        if !hint.is_empty() {
            let _ = write!(
                out,
                r#"<div class="cbi-value-description">{}</div>"#,
                description(p.lang.tr(hint))
            );
        }
        out.push_str("</div></div>");
    }

    pub(super) fn dialog(&self, out: &mut String, kind: Kind) {
        let p = self.p;
        let mount = kind == Kind::Mount;
        let title = p.t(if mount {
            "Mount Points - Mount Entry"
        } else {
            "Mount Points - Swap Entry"
        });
        let _ = write!(
            out,
            r#"<template id="{}-edit"><h4>{title}</h4><div class="cbi-map"><div class="cbi-section">"#,
            kind.name()
        );
        if mount {
            let _ = write!(
                out,
                r##"<ul class="cbi-tabmenu"><li class="cbi-tab" data-tab="general"><a href="#">{}</a></li><li class="cbi-tab-disabled" data-tab="advanced"><a href="#">{}</a></li></ul><div class="cbi-section-node cbi-section-node-tabbed"><div data-tab="general" data-tab-title="General" data-tab-active="true">"##,
                p.t("General Settings"),
                p.t("Advanced Settings")
            );
        } else {
            out.push_str(r#"<div class="cbi-section-node">"#);
        }
        self.field(out, kind, "enabled", "Enabled", "");
        self.field(
            out,
            kind,
            "uuid",
            "UUID",
            "If specified, mount the device by its UUID instead of a fixed device node",
        );
        self.field(
            out,
            kind,
            "label",
            "Label",
            "If specified, mount the device by the partition label instead of a fixed device node",
        );
        self.field(out,kind,"device","Device",r#"The device file of the memory or partition (<abbr title="for example">e.g.</abbr> <code>/dev/sda1</code>)"#);
        if mount {
            self.field(out, kind, "target", "Mount point", TARGET_HINT);
            self.field(out, kind, "__notice", "Root preparation", "");
            out.push_str(r#"</div><div data-tab="advanced" data-tab-title="Advanced" data-tab-active="false">"#);
            self.field(out, kind, "fstype", "Filesystem", "");
            self.field(out, kind, "options", "Mount options", OPTIONS_HINT);
            out.push_str("</div>");
        }
        let _ = write!(
            out,
            r#"</div></div></div><div class="button-row"><button class="btn cbi-button">{}</button> <button class="btn cbi-button cbi-button-positive important"{}>{}</button></div></template>"#,
            p.t("Dismiss"),
            self.disabled,
            p.t("Save")
        );
    }
}
