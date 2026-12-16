# AX3000T paired FE source builds

This disposable source-build entry does not change the default release,
ImageBuilder, SDK, CI, or a router. ImageBuilder cannot change a prebuilt
kernel. Use the hashed OpenWrt 25.12.6 source archive and prepare **two
new directories** on the normal build host:

```sh
./prepare.sh openwrt-981c978e.tar.gz /path/to/ax-fe-c c
./prepare.sh openwrt-981c978e.tar.gz /path/to/ax-fe-rust rust
```

The copies use the same device, stock partitions, AN8855 DTS, mt76
patch and Kconfig. The C tree has no FE payload. The Rust tree selects
FE at Kbuild time after the OpenWrt patch series, verifies the manifest
before staging and requires global Rust `mtk_probe` and `mtk_napi_tx` in
the final map. It keeps C PPE and WED as controls. Joint PPE/WED testing
uses the Linux stage entry with separately pinned candidates.

Both source builds use the wrapper `NEW_TREE/make-ax3000t` and the normal
OpenWrt prerequisites. The Rust invocation needs the project Rust
toolchain and its `aarch64-unknown-none-softfloat` core (set
`FE_SYSROOT=/path/to/sysroot` if not installed in the toolchain's default
sysroot). The kernel APK compatibility fingerprint differs between arms.
Use each arm's own set of externally built kmods; never use one arm to
satisfy the other's dependency.

`bash ../tests/openwrt-prepare.sh openwrt-981c978e.tar.gz` checks both
actual defconfigs, the matched shared inputs, manifest and rejection of
bad paths, source and selector. It does not compile a kernel, create a
bootable image or perform physical validation.
