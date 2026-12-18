//! Install is an explicit separate action. It can consume only the
//! main provider's selected image, never a mirror or a raw user URL.
use super::{
    App, Array, Download, HtmlInputElement, JSON, JsCast, JsValue, Result, Value, changes, child,
    field, get, put, transport, window,
};
use crate::reboot;
use js_sys::{Object, encode_uri_component};
use web_sys::{Blob, RequestCredentials, RequestInit, RequestRedirect, Response};

const FLASH: &str = "/cgi-bin/luci/admin/system/flash";

async fn send(init: &RequestInit, mime: &str) -> Result<Value> {
    init.set_method("POST");
    init.set_redirect(RequestRedirect::Error);
    init.set_credentials(RequestCredentials::SameOrigin);
    let headers = Object::new();
    put(&headers, "Content-Type", &mime.into())?;
    init.set_headers(&headers);
    let response = window()?
        .fetch_with_str_and_init(FLASH, init)
        .await?
        .dyn_into::<Response>()?;
    if response.status() != 200 {
        return Err(JsValue::NULL);
    }
    Ok(Value(response.json()?.await?))
}

impl App {
    pub(super) async fn install(&self, file: Download) -> Result {
        if !self.view.has_attribute("data-install") {
            return Err(JsValue::NULL);
        }
        let keep = child(&self.panel, "input[type=checkbox]")?
            .dyn_into::<HtmlInputElement>()?
            .checked();
        self.busy("downloading", &self.t("download-info"))?;
        let limit = get(&self.view, "data-free")?
            .parse::<u64>()
            .map_err(|_| JsValue::NULL)?;
        let image = transport::image(&file.url, limit).await?;
        let token = get(&self.view, "data-token")?;
        let prefix = format!("A{token}{}", file.sha);
        let payload = Blob::new_with_blob_sequence(&Array::of2(&prefix.into(), image.as_ref()))?;
        self.busy("uploading", &self.t("upload-info"))?;
        let upload = RequestInit::new();
        upload.set_body_opt_blob(Some(&payload));
        let reply = send(&upload, "application/octet-stream").await?;
        match field(&reply, "state")?.as_str() {
            "checksum" => return self.message("checksum", &self.t("mismatch")),
            "image" => {}
            _ => return Err(JsValue::NULL),
        }
        let ticket = field(&reply, "ticket")?;
        // The normal flash handler re-checks current ownership, digest,
        // size, platform policy, allow_backup and --test. Never set force.
        let command = Array::of3(&"flash".into(), &ticket.into(), &keep.into());
        for _ in 0..3 {
            command.push(&JsValue::FALSE);
        }
        let encoded = String::from(encode_uri_component(&String::from(JSON::stringify(
            &command,
        )?)));
        let install = RequestInit::new();
        install.set_body_opt_str(Some(&format!("token={token}&command={encoded}")));
        self.badge.remove();
        self.installing()?;
        let reply = send(&install, "application/x-www-form-urlencoded").await?;
        if field(&reply, "state")? != "flash" {
            return Err(JsValue::NULL);
        }
        let view = self.view.clone();
        let panel = self.panel.clone();
        changes::later(5_000, move || {
            let _ = reboot::reconnect(&view, &panel);
        })
    }
}
