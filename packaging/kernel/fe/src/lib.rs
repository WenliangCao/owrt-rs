// SPDX-License-Identifier: GPL-2.0-only
//! MediaTek Frame Engine. Linux owns all opaque objects and calls the
//! original callback ABI. No allocator, unwind path or userspace runtime.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

type Ptr = *mut core::ffi::c_void;

mod board;
mod control;
mod dma;
mod hw;
mod irq;
mod link;
mod probe;
mod rx;
mod stats;
mod tx;
