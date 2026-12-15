//! The public-key list is a partial view of an authorization file. Never
//! replace that file with the subset the current UI understands.
mod decode;
use crate::{
    bus::{Call, object, string},
    cgi::{Request, Response, Status, edit_lock},
    page::{Page, escape},
    session::Session,
};
use decode::{Size, decode};
use owrt_ubus::{base64, json::Json, status};
use std::fmt::Write as _;

pub const PATH: &str = "admin/system/admin/sshkeys";
const FILE: &str = "/etc/dropbear/authorized_keys";

fn read(bus: &mut impl Call, s: &Session) -> Result<Vec<u8>, Status> {
    let data = match s.invoke(
        bus,
        "file",
        "read",
        [("path", string(FILE)), ("base64", Json::Bool(true))],
    ) {
        Ok(r) => r,
        Err(status::NOT_FOUND) => return Ok(Vec::new()),
        Err(code) => return Err(Status::Ubus(code)),
    };
    data.get("data")
        .and_then(Json::as_bytes)
        .and_then(base64::decode)
        .ok_or(Status::Unavailable)
}

fn rows(page: &Page, file: &[u8]) -> String {
    let mut out = String::new();
    for line in file.split(|&b| b == b'\n') {
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        let line = line.trim();
        let Some(key) = decode(line) else { continue };
        let title = if key.comment.is_empty() {
            page.t("Unnamed key")
        } else {
            escape(key.comment)
        };
        let size = match key.size {
            Size::Bits(n) => page.t("%d Bit").replace("%d", &n.to_string()),
            Size::Nist(n) => format!("NIST P-{n}"),
            Size::Curve25519 => "Curve25519".to_owned(),
        };
        let _ = write!(
            out,
            r#"<div class="item" data-key="{}"><strong>{title}</strong><br><small>{}, {size}"#,
            escape(line),
            key.algorithm
        );
        if !key.options.is_empty() {
            // The translated label is a separate text run in LuCI. Keep
            // that boundary for the following monospace option list.
            let names = key.options.into_iter().collect::<Vec<_>>().join(", ");
            let _ = write!(
                out,
                " / <span>{}</span> <code>{}</code>",
                page.t("Options:"),
                escape(&names)
            );
        }
        let code = key.encoded;
        out.push_str("<br><code>");
        if code.len() > 68 {
            let _ = write!(out, "{}…{}", &code[..33], &code[code.len() - 34..]);
        } else {
            out.push_str(code);
        }
        out.push_str("</code></small></div>");
    }
    if out.is_empty() {
        let _ = write!(out, "<p>{}</p>", page.t("No public keys present yet."));
    }
    out
}

pub fn view(
    page: &Page,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<String, Status> {
    let file = read(bus, s)?;
    let mut out = format!(
        r#"<div id="view" data-sshkeys data-token="{}""#,
        escape(&s.token)
    );
    for (key, label) in [
        ("add", "Add key"),
        ("remove", "Delete key"),
        ("cancel", "Cancel"),
        ("close", "Close"),
        ("dismiss", "Dismiss"),
        ("failure", "Command failed"),
        ("denied", "Permission denied"),
        (
            "confirm",
            "Do you really want to delete the following SSH key?",
        ),
        (
            "invalid",
            "The given SSH public key is invalid. Please supply proper public RSA, ED25519 or ECDSA keys.",
        ),
        (
            "duplicate",
            "The given SSH public key has already been added.",
        ),
    ] {
        let _ = write!(out, r#" data-{key}="{}""#, page.t(label));
    }
    let disabled = if writable { "" } else { " disabled" };
    let description=page.t("Public keys allow for passwordless SSH logins with higher security than plain passwords. In order to upload a new key to the device, paste an OpenSSH-compatible public key or drag a <code>.pub</code> file into the input field.").replace("&lt;code&gt;.pub&lt;/code&gt;","<code>.pub</code>");
    let _ = write!(
        out,
        r#"><div><h2>{}</h2><div class="cbi-section-descr">{description}</div><div class="cbi-section-node"><div class="cbi-dynlist">{}<div class="add-item"><input class="cbi-input-text" type="text" placeholder="{}"{disabled}><button class="cbi-button"{disabled}>{}</button></div></div></div></div></div>"#,
        page.t("SSH-Keys"),
        rows(page, &file),
        page.t("Paste or drag SSH key file…"),
        page.t("Add key")
    );
    Ok(out)
}

enum Edit<'a> {
    Add(&'a str),
    Remove(&'a str),
}
impl Edit<'_> {
    fn apply(self, mut file: Vec<u8>) -> Result<Vec<u8>, &'static str> {
        let key = match self {
            Self::Add(k) | Self::Remove(k) => k,
        };
        if key.is_empty() || key != key.trim() || decode(key).is_none() {
            return Err("invalid");
        }
        let matches = |line: &[u8]| std::str::from_utf8(line).is_ok_and(|s| s.trim() == key);
        match self {
            Self::Add(_) => {
                if file.split(|&b| b == b'\n').any(matches) {
                    return Err("duplicate");
                }
                if !file.is_empty() && !file.ends_with(b"\n") {
                    file.push(b'\n');
                }
                file.extend_from_slice(key.as_bytes());
                file.push(b'\n');
            }
            Self::Remove(_) => {
                let mut updated = Vec::with_capacity(file.len());
                for line in file.split_inclusive(|&b| b == b'\n') {
                    if !matches(line) {
                        updated.extend_from_slice(line);
                    }
                }
                if updated.len() == file.len() {
                    return Err("stale");
                }
                if updated.is_empty() {
                    updated.push(b'\n');
                }
                file = updated;
            }
        }
        Ok(file)
    }
}

pub fn submit(
    page: &Page,
    req: &Request,
    bus: &mut impl Call,
    s: &Session,
    writable: bool,
) -> Result<Response, Status> {
    if !writable {
        return Err(Status::Forbidden);
    }
    let edit = if req.posted("remove").is_some() {
        Edit::Remove(req.submission(&s.token, "remove")?)
    } else {
        Edit::Add(req.submission(&s.token, "add")?)
    };
    // Resolve against fresh bytes, not a list supplied by the client.
    // CGI peers serialize; other file writers do not share this lock.
    let _lock = edit_lock()?;
    let file = match edit.apply(read(bus, s)?) {
        Ok(file) => file,
        Err(reason) => return Ok(Response::empty(Status::Bad).body(reason)),
    };
    // rpcd rejects a read of 256 KiB and above. Do not write an image
    // that cannot be read back by this editor.
    if file.len() >= 256 * 1024 {
        return Err(Status::TooLarge);
    }
    s.invoke(
        bus,
        "file",
        "write",
        [
            ("path", string(FILE)),
            ("mode", Json::Int(0o600)),
            ("data", string(base64::encode(&file))),
            ("base64", Json::Bool(true)),
        ],
    )
    .map_err(Status::Ubus)?;
    if read(bus, s)? != file {
        return Err(Status::Unavailable);
    }
    Ok(Response::json(
        object([("rows", string(rows(page, &file)))]).to_bytes(),
    ))
}
#[cfg(test)]
mod tests;
