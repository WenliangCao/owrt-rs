// SPDX-License-Identifier: GPL-2.0-only
//! MediaTek PPE driver. Only `platform` crosses the Linux ABI.
//! The kernel links one freestanding object; there is no userspace runtime.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

mod classifier;
mod debug;
mod engine;
mod flow;
mod platform;
mod wire;

const EINVAL: i32 = -22;
const EEXIST: i32 = -17;
const ENOENT: i32 = -2;
const ENODEV: i32 = -19;
const EOPNOTSUPP: i32 = -95;
const ETIMEDOUT: i32 = -110;
const ENOMEM: i32 = -12;
const EBUSY: i32 = -16;
const ENOSPC: i32 = -28;
const ENTRIES: usize = 1 << 14;
type Result<T> = core::result::Result<T, i32>;
