//! The device table is a view of current mounts, not fstab. Modal options
//! retain the UUID > label > path precedence of the installed LuCI view.
use super::super::render::{actions, description, dropdown_end, messages, row_actions};
use super::{BTreeSet, Config, FLAGS, Json, Kind, Page, members, offered, text};
use crate::{
    overview::{num, size},
    page::escape,
};
use std::fmt::Write as _;

const MOUNT_HELP: &str =
    "Mount Points define at which point a memory device will be attached to the filesystem";
const SWAP_HELP: &str = r#"If your physical memory is insufficient unused data can be temporarily swapped to a swap-device resulting in a higher amount of usable <abbr title="Random Access Memory">RAM</abbr>. Be aware that swapping data is a very slow process as the swap-device cannot be accessed with the high datarates of the <abbr title="Random Access Memory">RAM</abbr>."#;
const TARGET_HINT: &str = "Specifies the directory the device is attached to";
const OPTIONS_HINT: &str = "See \"mount\" manpage for details";
const COLUMNS: [(&str, &str, &str); 5] = [
    ("enabled", "Enabled", "FlagValue"),
    ("_device", "Device", "DummyValue"),
    ("target", "Mount point", "Value"),
    ("fstype", "Filesystem", "ListValue"),
    ("options", "Mount options", "Value"),
];

fn checked(row: &Json, key: &str, default: bool) -> &'static str {
    if text(row, key).map_or(default, |v| v == "1") {
        " checked"
    } else {
        ""
    }
}

// Match toFixed() on binary half-cent ties, e.g. 3.625 MiB -> 3.63.
fn amount(n: i64) -> String {
    let mut value = n as f64;
    for prefix in ["Ki", "Mi", "Gi", "Ti", "Pi", "Ei"] {
        if value <= 1024. {
            break;
        }
        value /= 1024.;
        if value <= 1024. && (value * 100.).fract() == 0.5 {
            return format!("{:.2} {prefix}B", (value * 100.).round() / 100.);
        }
    }
    size(n)
}

fn shown(device: &Json, value: Option<&str>) -> String {
    let path = escape(text(device, "dev").unwrap_or_default());
    let capacity = num(device, "size").filter(|n| *n > 0).map(amount);
    match (value, capacity) {
        (Some(v), Some(n)) => format!("{} ({path}, {n})", escape(v)),
        (Some(v), None) => format!("{} ({path})", escape(v)),
        (None, Some(n)) => format!("{path} ({n})"),
        (None, None) => path,
    }
}

fn flash(dev: &str) -> bool {
    ["/dev/mtdblock", "/dev/ubi", "/dev/ubiblock"]
        .iter()
        .any(|prefix| {
            dev.strip_prefix(prefix)
                .and_then(|s| s.as_bytes().first())
                .is_some_and(u8::is_ascii_digit)
        })
}

struct View<'a> {
    p: &'a Page<'a>,
    disabled: &'static str,
    devices: &'a Json,
    fs: &'a BTreeSet<String>,
}

impl View<'_> {
    fn usage(&self, out: &mut String, live: &[Json]) {
        let p = self.p;
        let _ = write!(
            out,
            r#"<h3>{}</h3><table class="table"><tbody><tr class="tr table-titles">"#,
            p.t("Mounted file systems")
        );
        let columns = ["Filesystem", "Mount Point", "Available", "Used", "Unmount"].map(|s| p.t(s));
        let class = |i| if matches!(i, 2 | 3) { " center" } else { "" };
        for (i, label) in columns.iter().enumerate() {
            let _ = write!(
                out,
                r#"<th class="th{}" data-sortable-row="true">{label}</th>"#,
                class(i)
            );
        }
        out.push_str("</tr>");
        let mut count = 0;
        for m in live {
            let (Some(dev), Some(path), Some(total), Some(free), Some(avail)) = (
                text(m, "device"),
                text(m, "mount"),
                num(m, "size"),
                num(m, "free"),
                num(m, "avail"),
            ) else {
                continue;
            };
            if total <= 0 || !(0..=total).contains(&free) {
                continue;
            }
            let used = total - free;
            let percent = (10000. * used as f64 / total as f64).round() / 100.;
            let button = if offered(path) {
                format!(
                    r#"<button class="btn cbi-button-remove" data-run="unmount" data-device="{}" data-mount="{}"{}>{}</button>"#,
                    escape(dev),
                    escape(path),
                    self.disabled,
                    columns[4]
                )
            } else {
                "-".to_owned()
            };
            let _ = write!(out, r#"<tr class="tr cbi-rowstyle-{}">"#, 1 + count % 2);
            count += 1;
            let cells = [
                escape(dev),
                escape(path),
                format!("{} / {}", amount(avail), amount(total)),
                format!("{percent:.2}% ({})", amount(used)),
                button,
            ];
            for (i, (v, title)) in cells.into_iter().zip(&columns).enumerate() {
                let _ = write!(
                    out,
                    r#"<td class="td{}" data-title="{title}">{v}</td>"#,
                    class(i)
                );
            }
            out.push_str("</tr>");
        }
        if count == 0 {
            let _ = write!(
                out,
                r#"<tr class="tr placeholder"><td class="td"><em>{}</em></td></tr>"#,
                p.t("Unable to obtain mount information")
            );
        }
        out.push_str("</tbody></table>");
    }

    fn flag(&self, out: &mut String, id: &str, key: &str, state: &str) {
        let _ = write!(
            out,
            r#"<div class="cbi-checkbox"><input type="checkbox" id="{id}" data-flag="{key}" value="1"{state}{}><label for="{id}"></label></div>"#,
            self.disabled
        );
    }

    fn globals(&self, out: &mut String, config: &Config, live: &[Json]) {
        let p = self.p;
        let _ = write!(
            out,
            r#"<div class="cbi-section"><h3>{}</h3>"#,
            p.t("Global Settings")
        );
        for (id, row) in config.globals() {
            let _ = write!(
                out,
                r#"<div class="cbi-section-node" data-global="{id}" data-section-id="{id}">"#
            );
            for (key, cmd, label, help) in [
                (
                    "_detect",
                    "detect",
                    "Generate Config",
                    "Find all currently attached filesystems and swap and replace configuration with defaults based on what was detected",
                ),
                (
                    "_mountall",
                    "mount",
                    "Mount attached devices",
                    "Attempt to enable configured mount points for attached devices",
                ),
            ] {
                let title = p.t(label);
                let _ = write!(
                    out,
                    r#"<div class="cbi-value" data-name="{key}" data-widget="CBI.ButtonValue"><label class="cbi-value-title">{title}</label><div class="cbi-value-field"><output><button class="cbi-button cbi-button-reload" data-run="{cmd}"{}>{title}</button></output><input type="hidden"><div class="cbi-value-description">{}</div></div></div>"#,
                    self.disabled,
                    p.t(help)
                );
            }
            for (k, d, label, help) in FLAGS {
                let widget = format!("widget.cbid.fstab.{id}.{k}");
                let _ = write!(
                    out,
                    r#"<div class="cbi-value" data-name="{k}" data-widget="CBI.FlagValue"><label class="cbi-value-title" for="{widget}">{}</label><div class="cbi-value-field">"#,
                    p.t(label)
                );
                self.flag(out, &widget, k, checked(row, k, d));
                let _ = write!(
                    out,
                    r#"<div class="cbi-value-description">{}</div></div></div>"#,
                    p.t(help)
                );
            }
            self.usage(out, live);
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }

    fn device<'a>(&'a self, row: &Json) -> (String, Option<&'a str>) {
        for (field, key, prefix) in [
            ("uuid", "uuid", "UUID: "),
            ("label", "label", "Label: "),
            ("device", "dev", ""),
        ] {
            let Some(v) = text(row, field).filter(|s| !s.is_empty()) else {
                continue;
            };
            let value = if field == "uuid" {
                v.to_lowercase()
            } else {
                v.to_owned()
            };
            let found = members(self.devices)
                .iter()
                .map(|(_, dev)| dev)
                .find(|dev| {
                    text(dev, key).is_some_and(|s| {
                        if key == "uuid" {
                            s.to_lowercase() == value
                        } else {
                            s == value
                        }
                    })
                });
            let detail = if let Some(dev) = found {
                shown(dev, (key != "dev").then_some(value.as_str()))
            } else {
                format!("{} (<em>{}</em>)", escape(&value), self.p.t("not present"))
            };
            return (
                format!("<span>{prefix}{detail}</span>"),
                found.and_then(|dev| text(dev, "type")),
            );
        }
        (format!("<em>{}</em>", self.p.t("none")), None)
    }

    fn grid(&self, out: &mut String, config: &Config, kind: Kind) {
        let p = self.p;
        let swap = kind == Kind::Swap;
        let (label, hint) = if swap {
            ("SWAP", SWAP_HELP)
        } else {
            ("Mount Points", MOUNT_HELP)
        };
        let name = kind.name();
        let _ = write!(
            out,
            r#"<div id="cbi-fstab-{name}" class="cbi-section cbi-tblsection" data-grid="{name}"><h3>{}</h3><div class="cbi-section-descr">{}</div><table class="table cbi-section-table"><thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles anonymous">"#,
            p.t(label),
            description(p.lang.tr(hint))
        );
        let columns = &COLUMNS[..if swap { 2 } else { 5 }];
        for &(k, label, widget) in columns {
            let width = if swap && k == "_device" {
                r#" style="width:90%""#
            } else {
                ""
            };
            let _ = write!(
                out,
                r#"<th class="th cbi-section-table-cell" data-widget="CBI.{widget}" data-name="{k}" data-sortable-row{width}>{}</th>"#,
                p.t(label)
            );
        }
        out.push_str(r#"<th class="th cbi-section-table-cell cbi-section-actions"></th></tr></thead><tbody class="tbody cbi-section-tbody">"#);
        if config.of(name).next().is_none() {
            let _ = write!(
                out,
                r#"<tr class="tr cbi-section-table-row placeholder"><td class="td"><em>{}</em></td></tr>"#,
                p.t("This section contains no values yet")
            );
        }
        for (id, row) in config.of(name) {
            let (device, actual) = self.device(row);
            let _ = write!(
                out,
                r#"<tr id="cbi-fstab-{id}" class="tr cbi-section-table-row" data-sid="{id}" data-section-id="{id}">"#
            );
            for &(k, label, _) in columns {
                let hint = match k {
                    "target" => TARGET_HINT,
                    "options" => OPTIONS_HINT,
                    _ => "",
                };
                let widget = if k == "enabled" {
                    "FlagValue"
                } else {
                    "DummyValue"
                };
                let _ = write!(
                    out,
                    r#"<td class="td cbi-value-field" data-title="{}" data-description="{}" data-name="{k}" data-widget="CBI.{widget}">"#,
                    p.t(label),
                    p.t(hint)
                );
                let v = text(row, k).filter(|s| !s.is_empty());
                match k {
                    "enabled" => {
                        out.push_str("<div>");
                        self.flag(
                            out,
                            &format!("widget.cbid.fstab.{id}.enabled"),
                            k,
                            checked(row, k, !swap),
                        );
                        out.push_str("</div>");
                    }
                    "_device" => out.push_str(&device),
                    "fstype" => {
                        let configured = v.unwrap_or("auto");
                        out.push_str(&escape(configured));
                        if let Some(t) = actual.filter(|x| !x.is_empty() && *x != configured) {
                            let _ = write!(out, " ({})", escape(t));
                        }
                    }
                    "options" => out.push_str(&escape(v.unwrap_or("defaults"))),
                    _ => {
                        if let Some(v) = v {
                            out.push_str(&escape(v));
                        } else {
                            let _ = write!(out, "<em>{}</em>", p.t("none"));
                        }
                    }
                }
                out.push_str("</td>");
            }
            row_actions(p, self.disabled, out);
        }
        let add = p.t("Add");
        let _ = write!(
            out,
            r#"</tbody></table><div class="cbi-section-create cbi-tblsection-create"><button class="cbi-button cbi-button-add" title="{add}"{}>{add}</button></div></div>"#,
            self.disabled
        );
    }
}

mod dialog;

pub(super) fn render(
    p: &Page,
    config: &Config,
    devices: &Json,
    live: &[Json],
    fs: &BTreeSet<String>,
    token: &str,
    write: bool,
) -> String {
    let disabled = if write { "" } else { " disabled" };
    let view = View {
        p,
        disabled,
        devices,
        fs,
    };
    let mut out = format!(
        r#"<div id="view" data-mounts data-token="{}" data-before="{}" data-values="{}" data-messages="{}" data-failure="{}"><div id="cbi-fstab" class="cbi-map"><h2 name="content">{}</h2>"#,
        escape(token),
        config.revision,
        escape(&config.values().to_compact()),
        messages(p),
        p.t("The <em>block mount</em> command failed with code %d"),
        p.t("Mount Points")
    );
    view.globals(&mut out, config, live);
    for kind in [Kind::Mount, Kind::Swap] {
        view.grid(&mut out, config, kind);
    }
    out.push_str("</div>");
    actions(p, disabled, &mut out);
    for kind in [Kind::Mount, Kind::Swap] {
        view.dialog(&mut out, kind);
    }
    out.push_str("</div>");
    out
}

#[test]
fn capacity_ties_and_flash_names_follow_the_view() {
    assert_eq!(amount(3801088), "3.63 MiB");
    assert!(flash("/dev/mtdblock12") && flash("/dev/ubiblock0_1") && flash("/dev/ubi1"));
    assert!(!flash("/dev/ubiquity") && !flash("/other/dev/mtdblock12"));
}
