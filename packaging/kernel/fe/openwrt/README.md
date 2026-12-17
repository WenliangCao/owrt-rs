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
the final map. Both retain C PPE and WED algorithms; the Rust arm also
changes FE consumer lifetime handling. Joint PPE/WED testing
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

## Reproduce the kernel, FIT and matching package comparison

From `packaging/kernel/fe`, on a Linux build host with the project's
fixed Rust toolchain, normal OpenWrt prerequisites, Python 3.10+,
GNU binutils, dtc/fdtget, dumpimage and unsquashfs:

```sh
export SDK=/path/to/private-extracted-openwrt-sdk-25.12.6-mediatek-filogic
export CROSS_COMPILE="$SDK/staging_dir/toolchain-aarch64_cortex-a53_gcc-14.3.0_musl/bin/aarch64-openwrt-linux-musl-"
export FE_IMAGE=/path/to/official-25.12.6-ax3000t-sysupgrade.bin
export FE_V_IMAGE=/path/to/owrt-rs-v0.4.1-ax3000t-sysupgrade.bin
export FE_SYSROOT=/path/to/rust-sysroot-with-softfloat-core
ARCHIVES=/path/to/verified-sources
D=$(mktemp -d)
set -eu
for mode in c rust; do
    JOBS=3 tests/openwrt-build.sh "$ARCHIVES" "$D/$mode" "$mode"
    python3 -B tests/openwrt-pair.py record "$mode" "$D/$mode" "$D/$mode-proof"
done
python3 -B tests/openwrt-pair.py compare "$D/c-proof" "$D/rust-proof"
```

Use a disposable copy of the [official SDK](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/sha256sums)
(archive SHA-256 `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`).
ARCHIVES contains `openwrt-981c978e.tar.gz` and the six filenames from
the hash list in [openwrt-build.sh](../tests/openwrt-build.sh). The two
public sysupgrade images are hash-pinned by [openwrt-check.py](../tests/openwrt-check.py).
All inputs must already be local. No shared cache, signing, rootfs assembly
or board access is needed. Keep binary proof directories private. The
two builds may run sequentially in separate trees: only the two smaller
records and the same FE source revision are necessary for the final
comparison. The controller reads the SDK host's apk, not a system apk.

The [results and limits](../../../../docs/reviews/fe/README.md) distinguish
identical companion files from intentionally distinct kernel package IDs.
Both variants must keep their own kmods and kernel together.

## Board firmware outside the kernel package set

With the same SDK, source archive and H/V references, use an additional
new directory and the upstream [linux-firmware archive](https://cdn.kernel.org/pub/linux/kernel/firmware/linux-firmware-20260221.tar.xz):

```sh
tests/openwrt-firmware.sh "$ARCHIVES/openwrt-981c978e.tar.gz" \
    "$ARCHIVES/linux-firmware-20260221.tar.xz" "$D/firmware"
```

This separate lane verifies the full archive hash, selectively unpacks
only the board firmware and license inputs, runs OpenWrt's unmodified
package install rules and verifies the resulting two APKs. It checks all
three firmware payloads against the extracted archive and each public
image. It does not rebuild or load proprietary firmware.
