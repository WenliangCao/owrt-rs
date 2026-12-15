//! Browser-only requests. Never proxy an arbitrary URL through the
//! router, forward a session, follow a provider redirect or retry POST.
use super::{Result, Value, window};
use js_sys::{Array, JSON, Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    AbortSignal, Blob, ReadableStreamDefaultReader, ReferrerPolicy, RequestCache,
    RequestCredentials, RequestInit, RequestRedirect, Response, Url,
};

/// Only an absolute HTTPS server, optionally with an API base path.
pub(super) fn origin(raw: &str) -> Result<String> {
    let parsed = Url::new(raw)?;
    if parsed.protocol() != "https:"
        || !parsed.username().is_empty()
        || !parsed.password().is_empty()
        || !parsed.search().is_empty()
        || !parsed.hash().is_empty()
        || parsed.origin() == window()?.location().origin()?
        || raw.contains(['?', '#', '\\'])
        || raw.chars().any(char::is_control)
    {
        return Err(JsValue::NULL);
    }
    Ok(parsed.href().trim_end_matches('/').to_owned())
}

async fn fetch(url: &str, body: Option<&str>, timeout: u32) -> Result<Response> {
    let opts = RequestInit::new();
    opts.set_credentials(RequestCredentials::Omit);
    opts.set_referrer_policy(ReferrerPolicy::NoReferrer);
    opts.set_redirect(RequestRedirect::Error);
    opts.set_cache(RequestCache::NoStore);
    opts.set_signal(Some(&AbortSignal::timeout_with_u32(timeout)));
    if let Some(payload) = body {
        opts.set_method("POST");
        opts.set_body_opt_str(Some(payload));
        let headers = js_sys::Object::new();
        Reflect::set(&headers, &"Content-Type".into(), &"application/json".into())?;
        opts.set_headers(&headers);
    }
    window()?
        .fetch_with_str_and_init(url, &opts)
        .await?
        .dyn_into()
}

// Limit decoded bytes, not the possibly absent or compressed Content-Length.
// Image chunks stay in the browser: no full-image Vec in the Wasm heap.
async fn bounded(response: &Response, limit: u64) -> Result<Blob> {
    let stream = response.body().ok_or(JsValue::NULL)?;
    let reader = ReadableStreamDefaultReader::new(&stream)?;
    let parts = Array::new();
    let mut remaining = limit;
    loop {
        let item = reader.read().await?;
        if Reflect::get(&item, &"done".into())?.as_bool() == Some(true) {
            break;
        }
        let chunk = Reflect::get(&item, &"value".into())?.dyn_into::<Uint8Array>()?;
        let Some(left) = remaining.checked_sub(u64::from(chunk.length())) else {
            drop(reader.cancel());
            return Err(JsValue::NULL);
        };
        remaining = left;
        if chunk.length() != 0 {
            parts.push(&chunk);
        }
    }
    Blob::new_with_u8_array_sequence(&parts)
}

pub(super) struct Reply {
    pub status: u16,
    pub text: String,
}
impl Reply {
    pub fn json(&self) -> Result<Value> {
        let data = Value(JSON::parse(&self.text)?);
        data.is_map().then_some(data).ok_or(JsValue::NULL)
    }
    pub fn success(&self) -> Result<Value> {
        if self.status != 200 {
            return Err(JsValue::NULL);
        }
        self.json()
    }
}

pub(super) async fn api(url: &str, body: Option<&str>) -> Result<Reply> {
    let response = fetch(url, body, 30_000).await?;
    let data = bounded(&response, 4 * 1024 * 1024).await?;
    Ok(Reply {
        status: response.status(),
        text: data.text().await?.as_string().ok_or(JsValue::NULL)?,
    })
}

pub(super) async fn image(url: &str, limit: u64) -> Result<Blob> {
    let response = fetch(url, None, 300_000).await?;
    if response.status() != 200 {
        return Err(JsValue::NULL);
    }
    let blob = bounded(&response, limit).await?;
    (blob.size() > 0.).then_some(blob).ok_or(JsValue::NULL)
}

pub(super) async fn interval() -> Result<()> {
    let w = window()?;
    Promise::new(&mut |resolve, reject| {
        if let Err(e) = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 5_000) {
            let _ = reject.call1(&JsValue::NULL, &e);
        }
    })
    .await?;
    Ok(())
}
