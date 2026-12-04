#![cfg_attr(target_os = "linux", deny(warnings))]
#![forbid(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

//! Zero-fork steady-state WARP failover daemon library.

pub mod config;
pub mod daemon;
pub mod net;
pub mod probe;
pub mod state;
pub mod syslog;
