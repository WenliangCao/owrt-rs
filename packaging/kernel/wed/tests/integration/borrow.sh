#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-only
# A callback argument and a locked lookup must both outlive any device access.
set -euo pipefail
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
cp "$(dirname "$0")/../../platform.rs" "$out/"
cd "$out"
cat > reject.rs <<'RUST'
#![allow(dead_code)]
mod platform;
type Raw = *mut core::ffi::c_void;
use platform::{Device, Registry};
fn escape_guard() -> Option<Device<'static>> {
    Registry::lock().attached(0)
}
unsafe fn escape_callback(raw: Raw) -> Device<'static> {
    unsafe { Device::callback(&raw) }
}
fn forge() -> Device<'static> {
    Device(core::ptr::NonNull::dangling(), core::marker::PhantomData)
}
RUST
cargo -V | grep -F huacnlee/cargo
if rustc --edition=2024 --crate-type=lib --emit=metadata --error-format=short reject.rs 2> errors; then
    exit 1
fi
cat errors
test "$(grep -c 'error\[E0515\]' errors)" = 2
grep -Fq 'error[E0423]' errors
echo WED-BORROW-PASS
