//! Identity of this UI asset set, not a runtime capability check.
//! Pinned by packaging/image/native-25.12.6.json and verified at staging.
#[cfg(not(feature = "openwrt-25-12-7"))]
pub const VERSION: &str = "26.288.56989~75a306d";
#[cfg(not(feature = "openwrt-25-12-7"))]
pub const BRANCH: &str = "LuCI (HEAD detached at 75a306df) branch";

#[cfg(feature = "openwrt-25-12-7")]
pub const VERSION: &str = "26.351.65177~4574ce5";
#[cfg(feature = "openwrt-25-12-7")]
pub const BRANCH: &str = "LuCI (HEAD detached at 4574ce50) branch";
