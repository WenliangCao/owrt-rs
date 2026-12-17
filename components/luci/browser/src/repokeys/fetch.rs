//! Explicit browser GET, never a router-side URL fetch. Keep CORS,
//! suppress credentials and referrers, and bound the decoded response.
use super::{Batch, Editor, Kind, notice, trim};
use js_sys::{Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{
    AbortSignal, ReadableStreamDefaultReader, ReferrerPolicy, RequestCredentials, RequestInit,
    Response, Url,
};

const LIMIT: usize = 8192;

fn failed(editor: &Editor) -> Result<(), JsValue> {
    editor.view.remove_attribute("data-pending")?;
    editor.warn("fetch-error", &editor.label("failure"))
}

impl Batch {
    pub(super) fn fetch(self, text: &str) -> Result<(), JsValue> {
        let Ok(url) = Url::new(text) else {
            return failed(&self.editor);
        };
        if !matches!(url.protocol().as_str(), "http:" | "https:")
            || !url.username().is_empty()
            || !url.password().is_empty()
        {
            return failed(&self.editor);
        }
        let init = RequestInit::new();
        init.set_credentials(RequestCredentials::Omit);
        init.set_referrer_policy(ReferrerPolicy::NoReferrer);
        init.set_signal(Some(&AbortSignal::timeout_with_u32(30000)));
        notice::timed(
            &self.editor.view,
            &self.editor.label("fetch"),
            "",
            Kind::Info,
            5000,
        )?;
        let reply = web_sys::window()
            .ok_or(JsValue::NULL)?
            .fetch_with_str_and_init(&url.href(), &init);
        self.then(&reply, |batch, value| {
            let response = value.dyn_into::<Response>()?;
            if response.status() != 200 {
                batch.editor.warn(
                    "fetch-error",
                    &batch
                        .editor
                        .label("http")
                        .replace("%d", &response.status().to_string()),
                )?;
                return batch.finish();
            }
            let Some(body) = response.body() else {
                return batch.too_large();
            };
            let reader = ReadableStreamDefaultReader::new(&body)?;
            let path = Url::new(&response.url())?.pathname();
            let name = path.rsplit('/').next().unwrap_or_default().to_owned();
            batch.chunk(reader, name, Vec::new());
            Ok(())
        });
        Ok(())
    }
    fn then(
        self,
        promise: &Promise,
        ok: impl FnOnce(Self, JsValue) -> Result<(), JsValue> + 'static,
    ) {
        let owner = self.editor.clone();
        let error = owner.clone();
        let resolve = Closure::<dyn FnMut(JsValue)>::once(move |v| {
            if ok(self, v).is_err() {
                let _ = failed(&owner);
            }
        });
        let reject = Closure::<dyn FnMut(JsValue)>::once(move |reason: JsValue| {
            // This is the upstream untranslated transport diagnostic.
            // Never copy an exception or a user-supplied URL to the page.
            let timed_out = Reflect::get(&reason, &"name".into())
                .ok()
                .and_then(|value| value.as_string())
                .as_deref()
                == Some("TimeoutError");
            let message = if timed_out {
                "XHR request timed out"
            } else {
                "XHR request aborted by browser"
            };
            let _ = error.view.remove_attribute("data-pending");
            let _ = error.warn("fetch-error", message);
        });
        drop(promise.then2(&resolve, &reject));
        let _ = resolve.into_js_value();
        let _ = reject.into_js_value();
    }

    fn too_large(self) -> Result<(), JsValue> {
        self.editor.warn("large", &self.editor.label("long"))?;
        self.finish()
    }

    fn chunk(self, reader: ReadableStreamDefaultReader, name: String, mut bytes: Vec<u8>) {
        self.then(&reader.read(), move |batch, item| {
            if Reflect::get(&item, &"done".into())?.as_bool() == Some(true) {
                let text = String::from_utf8(bytes).map_err(|_| JsValue::NULL)?;
                let data = trim(&text);
                // The original measures UTF-16 code units after trim.
                return match data.encode_utf16().count() {
                    0 => batch.too_large(),
                    1..=31 => {
                        batch.editor.warn("empty", &batch.editor.label("short"))?;
                        batch.finish()
                    }
                    32..=LIMIT => batch.submit(false, &name, data),
                    _ => batch.too_large(),
                };
            }
            let part = Reflect::get(&item, &"value".into())?.dyn_into::<Uint8Array>()?;
            if bytes.len() + part.length() as usize > 4 * LIMIT {
                drop(reader.cancel());
                return batch.too_large();
            }
            bytes.extend_from_slice(&part.to_vec());
            batch.chunk(reader, name, bytes);
            Ok(())
        })
    }
}
