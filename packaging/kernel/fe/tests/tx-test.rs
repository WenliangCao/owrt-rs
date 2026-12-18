// SPDX-License-Identifier: GPL-2.0-only
#![deny(unsafe_op_in_unsafe_fn)]
type Ptr = *mut core::ffi::c_void;
#[path = "../src/tx.rs"]
mod tx;
