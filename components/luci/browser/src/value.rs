//! Borrow the browser's JSON decoder; the RPC reply is never evaluated.
//! Only arrays are iterated as lists. A malformed member is not a panic.
use crate::html::escape;
use js_sys::{Array, JSON, Object, Reflect};
use wasm_bindgen::{JsCast, JsValue};

#[derive(Clone)]
pub(super) struct Value(pub(super) JsValue);

// rpcd uses false for a lease with no expiry. Zero seconds means expired.
pub(super) fn active_lease_seconds(expires: &JsValue) -> Option<i64> {
    if expires.as_bool() == Some(false) {
        return Some(0);
    }
    let seconds = expires.as_f64()?;
    (seconds >= 1. && seconds.fract() == 0.).then_some(seconds as i64)
}

impl Value {
    pub(super) fn get(&self, key: &str) -> Self {
        Self(Reflect::get(&self.0, &key.into()).unwrap_or(JsValue::UNDEFINED))
    }
    pub(super) fn pair(&self) -> Option<(Self, Self)> {
        let a = self.0.dyn_ref::<Array>()?;
        (a.length() >= 2).then(|| (Self(a.get(0)), Self(a.get(1))))
    }
    pub(super) fn items(&self) -> impl Iterator<Item = Self> + '_ {
        self.0
            .dyn_ref::<Array>()
            .into_iter()
            .flat_map(|a| a.iter().map(Self))
    }
    pub(super) fn is_list(&self) -> bool {
        Array::is_array(&self.0)
    }
    pub(super) fn is_map(&self) -> bool {
        self.0.is_object() && !self.is_list()
    }
    pub(super) fn present(&self) -> bool {
        !self.0.is_null() && !self.0.is_undefined()
    }
    pub(super) fn truthy(&self) -> bool {
        self.0.is_truthy()
    }
    pub(super) fn compact(&self) -> String {
        JSON::stringify(&self.0)
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default()
    }
    pub(super) fn raw(&self) -> String {
        self.0.as_string().unwrap_or_else(|| self.compact())
    }
    pub(super) fn text(&self) -> String {
        escape(&self.raw())
    }
    pub(super) fn number(&self) -> f64 {
        self.0.as_f64().unwrap_or_default()
    }
    pub(super) fn entry(&self) -> Option<(String, Self)> {
        if !self.is_map() {
            return None;
        }
        let keys = Object::keys(self.0.dyn_ref::<Object>()?);
        let k = keys.get(keys.length().checked_sub(1)?).as_string()?;
        let value = self.get(&k);
        Some((k, value))
    }
}
