//! Same Bootstrap layout as the JSON map. Only installed capability
//! branches render; neither host paths nor operator text become markup.
use super::{
    Layout, Page, revision,
    upload::{Gate, Receipt, Verdict},
};
use crate::page::escape;
use std::fmt::Write as _;

fn section(out: &mut String, page: &Page, title: &str, description: &str) {
    let _ = write!(
        out,
        r#"<div class="cbi-value" data-name="actions" data-widget="CBI.ContainerValue"><div class="cbi-section"><h3>{}</h3><div class="cbi-section-descr">{}</div><div class="cbi-section-node" data-section-id="actions">"#,
        page.t(title),
        page.t(description)
    );
}
fn button(out: &mut String, page: &Page, name: &str, label: &str, title: &str, disabled: &str) {
    let style = match name {
        "reset" => "negative important",
        "showlist" => "action",
        _ => "action important",
    };
    let _ = write!(
        out,
        r#"<div class="cbi-value" data-name="{name}" data-widget="CBI.ButtonValue"><label class="cbi-value-title">{}</label><div class="cbi-value-field"><output><button class="cbi-button cbi-button-{style}" data-action="{name}"{disabled}>{}</button></output><input type="hidden">"#,
        page.t(label),
        page.t(title)
    );
    if name == "restore" {
        let _=write!(out,r#"<div class="cbi-value-description">{}</div>"#,page.t("Custom files (certificates, scripts) may remain on the system. To prevent this, perform a factory-reset first."));
    }
    out.push_str("</div></div>");
}
pub(super) fn view(
    page: &Page,
    layout: &Layout,
    patterns: &str,
    token: &str,
    writable: bool,
) -> String {
    let disabled = if writable { "" } else { " disabled" };
    let readonly = if writable { "" } else { " readonly" };
    let mut out = format!(
        r#"<div id="view" data-flash data-token="{}" data-revision="{}""#,
        escape(token),
        revision(patterns)
    );
    for (key, value) in [
        ("question", "Do you really want to erase all settings?"),
        ("saved", "Contents have been saved."),
        ("failure", "Command failed"),
        ("denied", "Permission denied"),
        ("name-label", "Name"),
        ("size-label", "Size"),
        ("bad-save", "Unable to save contents: %s"),
        ("aborted", "Upload has been cancelled"),
        ("late", "Device unreachable! Still waiting for device..."),
        ("check-image", "Checking image…"),
        ("checking", "Checking archive…"),
    ] {
        let _ = write!(out, r#" data-{key}="{}""#, page.t(value));
    }
    let actions = page.t("Actions");
    let config = page.t("Configuration");
    let _ = write!(
        out,
        r##"><div id="cbi-json" class="cbi-map"><h2 name="content">{}</h2><ul class="cbi-tabmenu"><li class="cbi-tab" data-tab="Actions"><a href="#">{actions}</a></li><li class="cbi-tab-disabled" data-tab="config"><a href="#">{config}</a></li></ul><div class="cbi-map-tabbed" data-initialized="true"><div class="cbi-section" data-tab="Actions" data-tab-title="{actions}" data-tab-active="true"><div id="cbi-json-actions" class="cbi-section-node" data-section-id="actions">"##,
        page.t("Flash operations")
    );
    section(
        &mut out,
        page,
        "Backup",
        r#"Click "Generate archive" to download a tar archive of the current configuration files."#,
    );
    button(
        &mut out,
        page,
        "dl_backup",
        "Download backup",
        "Generate archive",
        disabled,
    );
    out.push_str("</div></div></div>");
    section(
        &mut out,
        page,
        "Restore",
        r#"To restore configuration files, you can upload a previously generated backup archive here. To reset the firmware to its initial state, click "Perform reset" (only possible with squashfs images)."#,
    );
    if layout.reset {
        button(
            &mut out,
            page,
            "reset",
            "Reset to defaults",
            "Perform reset",
            disabled,
        )
    }
    button(
        &mut out,
        page,
        "restore",
        "Restore backup",
        "Upload archive...",
        disabled,
    );
    out.push_str("</div></div></div>");
    if !layout.blocks.is_empty() {
        section(
            &mut out,
            page,
            "Save mtdblock contents",
            r#"Click "Save mtdblock" to download specified mtdblock file. (NOTE: THIS FEATURE IS FOR PROFESSIONALS! )"#,
        );
        let _ = write!(
            out,
            r#"<div class="cbi-value" data-name="mtdselect" data-widget="CBI.ListValue"><label class="cbi-value-title" for="widget.cbid.json.actions.mtdselect">{}</label><div class="cbi-value-field"><div><select id="widget.cbid.json.actions.mtdselect" class="cbi-input-select"{disabled}>"#,
            page.t("Choose mtdblock")
        );
        for (id, name) in &layout.blocks {
            let _ = write!(out, r#"<option value="{id}">{}</option>"#, escape(name));
        }
        out.push_str("</select></div></div></div>");
        button(
            &mut out,
            page,
            "mtddownload",
            "Download mtdblock",
            "Save mtdblock",
            disabled,
        );
        out.push_str("</div></div></div>");
    }
    section(
        &mut out,
        page,
        "Flash new firmware image",
        if layout.platform {
            "Upload a sysupgrade-compatible image here to replace the running firmware."
        } else {
            "Sorry, there is no sysupgrade support present; a new firmware image must be flashed manually. Please refer to the wiki for device specific install instructions."
        },
    );
    if layout.platform {
        button(
            &mut out,
            page,
            "sysupgrade",
            "Image",
            "Flash image...",
            disabled,
        );
    }
    out.push_str("</div></div></div></div></div>");
    let _=write!(out,r#"<div class="cbi-section" data-tab="config" data-tab-title="{config}"><h3>{config}</h3><div class="cbi-section-descr">{}</div><div id="cbi-json-config" class="cbi-section-node" data-section-id="config">"#,page.t("This is a list of shell glob patterns for matching files and directories to include during sysupgrade. Modified files in /etc/config/ and certain other configurations are automatically preserved."));
    button(
        &mut out,
        page,
        "showlist",
        "Show current backup file list",
        "Open list...",
        disabled,
    );
    // A leading newline is consumed by the HTML parser.
    let _ = write!(
        out,
        r#"<div class="cbi-value" data-name="editlist" data-widget="CBI.TextValue"><div style="width:100%"><textarea id="widget.cbid.json.config.editlist" class="cbi-input-textarea"{readonly} style="width:100%" rows="30" wrap="off">
{}</textarea></div></div></div><div class="cbi-page-actions"><button class="cbi-button cbi-button-save" data-action="save"{disabled}>{}</button></div></div></div></div>"#,
        escape(patterns),
        page.t("Save")
    );
    if writable {
        let _ = write!(
            out,
            r#"<template data-content="pick"><h4>{}</h4><p>{}</p><div style="display:flex"><div class="left" style="flex:1"><input type="file" style="display:none"><button class="btn cbi-button" data-action="browse">{}</button></div><div class="right" style="flex:1"><button class="btn" data-action="dismiss">{}</button> <button class="btn cbi-button-action important" data-action="upload" disabled>{}</button></div></div></template><template data-content="upload"><h4>{}</h4><div class="cbi-progressbar" title="0%"><div style="width:0"></div></div></template>"#,
            page.t("Uploading file…"),
            page.t("Please select the file to upload."),
            page.t("Browse…"),
            page.t("Cancel"),
            page.t("Upload"),
            page.t("Uploading file…")
        );
        for (name, title, content) in [
            (
                "verify",
                "Checking image…",
                "Verifying the uploaded image file.",
            ),
            (
                "reset",
                "Erasing...",
                "The system is erasing the configuration partition now and will reboot itself when finished.",
            ),
            (
                "restore",
                "Rebooting…",
                "The system is rebooting now. If the restored configuration changed the current LAN IP address, you might need to reconnect manually.",
            ),
            (
                "flash",
                "Flashing…",
                "The system is flashing now.<br /> DO NOT POWER OFF THE DEVICE!<br /> Wait a few minutes before you try to reconnect. It might be necessary to renew the address of your computer to reach the device again, depending on your settings.",
            ),
        ] {
            let tag = if name == "verify" { "span" } else { "p" };
            let _ = write!(
                out,
                r#"<template data-content="{name}"><h4>{}</h4><{tag} class="spinning">{}</{tag}></template>"#,
                page.t(title),
                breaks(page, content)
            );
        }
    }
    out.push_str("</div>");
    out
}
fn breaks(page: &Page, text: &str) -> String {
    page.t(text).replace("&lt;br /&gt;", "<br>")
}
pub(super) fn list(page: &Page, raw: &str) -> String {
    let mut out=format!("<h4>{}</h4><p>{}</p><ul>",page.t("Backup file list"),page.t("Below is the determined list of files to backup. It consists of changed configuration files marked by opkg, essential base files and the user defined backup patterns."));
    for line in raw.trim().split('\n') {
        let _ = write!(out, "<li>{}</li>", escape(line));
    }
    let _ = write!(
        out,
        r#"</ul><div class="right"><button class="btn" data-action="dismiss">{}</button></div>"#,
        page.t("Dismiss")
    );
    out
}
fn confirm(page: &Page, disabled: bool) -> String {
    let disable = if disabled { " disabled" } else { "" };
    format!(
        r#"<div class="right"><button class="btn" data-action="cancel">{}</button> <button class="btn cbi-button-action important" data-action="continue"{disable}>{}</button></div>"#,
        page.t("Cancel"),
        page.t("Continue")
    )
}
pub(super) fn restore(page: &Page, entries: &str) -> String {
    format!("<h4>{}</h4><p>{}</p><pre>{}</pre>{}",page.t("Apply backup?"),page.t(r#"The uploaded backup archive appears to be valid and contains the files listed below. Press "Continue" to restore the backup and reboot, or "Cancel" to abort the operation."#),escape(entries),confirm(page,false))
}
pub(super) fn image(page: &Page, file: &Receipt, v: &Verdict) -> String {
    let mut out = format!(
        "<h4>{}</h4><p>{}</p><ul>",
        page.t("Flash image?"),
        breaks(
            page,
            "The flash image was uploaded. Below is the checksum and file size listed, compare them with the original file to ensure data integrity. <br /> Click 'Continue' below to start the flash procedure."
        )
    );
    for (label, text) in [
        ("Size", crate::amount::bytes(file.len as i64)),
        ("MD5", file.md5.clone()),
        ("SHA256", file.sha.clone()),
    ] {
        let _ = write!(out, "<li>{}: {}</li>", page.t(label), escape(&text));
    }
    // Bootstrap gives the space after the input its own text run.
    // Merging it with the label shifts glyphs even at equal box widths.
    let keep = if v.keep { " checked" } else { " disabled" };
    let _ = write!(
        out,
        r#"</ul><p><label class="btn"><input type="checkbox" name="keep"{keep}> <span>{}</span></label></p>"#,
        page.t("Keep settings and retain the current configuration")
    );
    if !v.valid || !v.fits {
        out.push_str("<hr>");
    }
    if !v.fits {
        let _=write!(out,r#"<p class="alert-message">{}</p>"#,page.t("It appears that you are trying to flash an image that does not fit into the flash memory, please verify the image file!"));
    }
    let detail = escape(&v.test.stderr);
    if !v.valid {
        let extra = if detail.is_empty() {
            String::new()
        } else {
            format!("{detail}<br><br>")
        };
        let _=write!(out,r#"<p class="alert-message">{extra}{}</p>"#,page.t("The uploaded image file does not contain a supported format. Make sure that you choose the generic image format for your platform."));
    }
    if v.keep {
        for (name, label) in [
            (
                "skip",
                "Skip from backup files that are equal to those in /rom",
            ),
            (
                "pkgs",
                "Include in backup a list of current installed packages at /etc/backup/installed_packages.txt",
            ),
        ] {
            if name == "skip" && !v.skip {
                continue;
            }
            let _ = write!(
                out,
                r#"<p><label class="btn"><input type="checkbox" name="{name}"> <span>{}</span></label></p>"#,
                page.t(label)
            );
        }
    } else {
        let _ = write!(
            out,
            r#"<p class="alert-message">{}</p>"#,
            page.t("The uploaded firmware does not allow keeping current configuration.")
        );
    }
    if v.test.code != 0 {
        let _ = write!(
            out,
            r#"<p class="alert-message danger"><label>{}<br><br>{detail}</label></p>"#,
            page.t("Image check failed:")
        );
    }
    if v.gate == Gate::Force {
        let _=write!(out,r#"<p><label class="btn alert-message danger"><input type="checkbox" name="force"> <span>{}</span><br><br>{}</label></p>"#,page.t("Force upgrade"),page.t("Select 'Force upgrade' to flash the image even if the image format check fails. Use only if you are sure that the firmware is correct and meant for your device!"));
    }
    out.push_str(&confirm(page, v.gate != Gate::Allowed));
    out
}
