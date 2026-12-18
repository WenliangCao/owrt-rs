use super::{Key, Store, reserved};
use crate::page::{Page, escape};
use std::fmt::Write as _;

pub(super) fn view(page: &Page, token: &str, store: Store, keys: &[Key], writable: bool) -> String {
    let mut out = format!(
        r#"<div id="view" data-repokeys data-store="{}" data-token="{}""#,
        store.name(),
        escape(token)
    );
    for (key, label) in [
        ("dismiss", "Dismiss"),
        ("add", "Add key"),
        ("remove", "Delete key"),
        ("cancel", "Cancel"),
        (
            "confirm",
            "Really delete the following software repository public key?",
        ),
        (
            "duplicate",
            "The given software repository public key is already present.",
        ),
        ("invalid", "Invalid key format"),
        (
            "format",
            match store {
                Store::Apk => {
                    "This key does not appear to be in PEM format, which is required in an apk environment."
                }
                Store::Opkg => {
                    "This key appears to be in PEM format, which is not supported in an opkg environment."
                }
            },
        ),
        ("fetch", "Fetching key from URL…"),
        ("fetch-error", "Failed to fetch key"),
        ("http", "HTTP error %d"),
        ("large", "Key file too large"),
        (
            "long",
            "Fetched content seems too long. Maximum 8192 bytes.",
        ),
        ("empty", "Invalid or empty key file"),
        ("short", "Fetched content seems empty or too short."),
        ("failure", "Command failed"),
        ("denied", "Permission denied"),
    ] {
        let _ = write!(out, r#" data-{key}="{}""#, page.t(label));
    }
    let title = page.t("Repository Public Keys");
    let description=page.t("Each software repository public key (from official or third party repositories) allows packages in lists signed by it to be installed by the package manager.");
    let location = page
        .t("Each key is stored as a file in %s.")
        .replace("%s", &format!("<code>{}</code>", store.dir()));
    let name = page.t("Name");
    let key = page.t("Key");
    let delete = page.t("Delete");
    let _ = write!(
        out,
        concat!(
            r#"><div id="cbi-json" class="cbi-map"><h2 name="content">{}</h2><div class="cbi-map-descr">{}<br>{}</div>"#,
            r#"<div id="cbi-json-keys" class="cbi-section cbi-tblsection"><table class="table cbi-section-table">"#,
            r#"<thead class="thead cbi-section-thead"><tr class="tr cbi-section-table-titles anonymous">"#,
            r#"<th class="th cbi-section-table-cell" data-widget="CBI.DummyValue" style="width: 20%;">{}</th>"#,
            r#"<th class="th cbi-section-table-cell" data-widget="CBI.TextValue">{}</th></tr></thead><tbody class="tbody cbi-section-tbody">"#
        ),
        title, description, location, name, key
    );
    for (i, k) in keys.iter().enumerate() {
        let filename = escape(&k.name);
        let text = escape(&k.content).replace('\r', "&#13;");
        let disabled = if reserved(&k.name) { " disabled" } else { "" };
        // Keep the exact bytes (including CRLF) separate from the textarea
        // value. HTML normalizes newlines in form controls.
        let _ = write!(
            out,
            r#"<tr id="cbi-json-keys{i}" class="tr cbi-section-table-row" data-sid="keys{i}" data-section-id="keys{i}"><td class="td cbi-value-field" data-title="{name}" data-description="" data-name="filename" data-widget="CBI.DummyValue"><div id="cbi-json-keys{i}-filename" data-index="0" data-depends="[]" data-field="cbid.json.keys{i}.filename"><output for="cbid.json.keys{i}.filename">{filename}</output><input id="cbid.json.keys{i}.filename" type="hidden" value="{filename}"></div></td>"#
        );
        let _ = write!(
            out,
            r#"<td class="td cbi-value-field" data-title="{key}" data-description="" data-name="key" data-widget="CBI.TextValue"><div id="cbi-json-keys{i}-key" data-index="1" data-depends="[]" data-field="cbid.json.keys{i}.key"><div id="cbid.json.keys{i}.key"><textarea id="widget.cbid.json.keys{i}.key" class="cbi-input-textarea" readonly cols="85" rows="5" wrap="off" style="font-family: monospace;">
{text}</textarea></div></div></td><td class="td middle cbi-section-actions"><div><button class="cbi-button cbi-button-negative remove" data-name="{filename}" data-seen="{text}"{disabled}>{delete}</button></div></td></tr>"#
        );
    }
    if keys.is_empty() {
        let _ = write!(
            out,
            r#"<tr class="tr cbi-section-table-row placeholder"><td class="td"><em>{}</em></td></tr>"#,
            page.t("This section contains no values yet")
        );
    }
    let disabled = if writable { "" } else { " disabled" };
    out.push_str(r#"</tbody></table></div><div class="cbi-section"><div id="cbi-json-fup" class="cbi-section-node" data-section-id="fup"><div class="cbi-value" id="cbi-json-fup-_newkey" data-index="0" data-depends="[]" data-field="cbid.json.fup._newkey" data-name="_newkey" data-widget="CBI.DummyValue"><output for="cbid.json.fup._newkey"><div class="cbi-section-node"><div class="cbi-section-descr">"#);
    let _=write!(out,r#"{}</div><div style="height: 20px"> </div><textarea id="key-input" aria-label="{}" class="cbi-input-text" type="text" style="width: 100%; min-height: 120px;" placeholder="{}"{disabled}></textarea><div class="right"><button class="cbi-button"{disabled}>{}</button></div></div></output><input id="cbid.json.fup._newkey" type="hidden" value="{{}}"></div></div></div></div></div>"#,
        page.t("Add new repository public key by pasting its content, a file, or a URL."),
        page.t("Paste or drag repository public key"),
        page.t("Paste content of a file, or a URL to a key file, or drag and drop here to upload a software repository public key…"),
        page.t("Add key"));
    out
}
