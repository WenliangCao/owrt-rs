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
Both variants must keep their own kmods and kernel together. The
comparison also resolves the final netdev, ethtool and phylink callback
slots from each Image using its vmlinux symbols. It checks which slots
are populated and which functions they name, not runtime semantics.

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

## Disposable offline image rehearsal (not a release)

Run this **after** the paired builds and firmware lane above. The
commands below assume both build trees are available. For sequential
builds, run the firmware lane first, capture both the kernel and image
records for one arm before retiring its tree and repeat for the other.
Only the comparison steps need records from both arms.

```sh
set -eu
python3 -B tests/openwrt-pair.py compare "$D/c-proof" "$D/rust-proof" >"$D/kernels.json"
for mode in c rust; do
    python3 -B tests/openwrt-image.py record "$mode" "$D/$mode" "$D/firmware" >"$D/$mode.json"
done
python3 -B tests/openwrt-image.py compare "$D/kernels.json" "$D/c.json" "$D/rust.json"
```

Each record starts separately from the hash-locked official (H) and
v0.4.1 (V) public roots. Only the selected kmods, kernel marker and
two firmware packages enter a temporary APK index. This index contains
only our own verified, unsigned local products. The SDK resolver is
offline with no configured repository, cache, hook or package script.
It must satisfy the original explicit world, changing only the kernel
version and (on V) the lab bundle pin described below. The test rechecks
all installed package IDs and dependencies for those replacements,
the stored package scripts and every owned file. No other package or
path may disappear.

V has a priority-100 `owrt-control-plane` replacement for `mt76.ko`.
A new kmod package record alone does **not** make its bytes win. Both FE
arms already build mt76 with the same 910 patch. In the temporary V
copy only, first repackage the pinned control files at a distinct lab
version without that redundant override, retaining the pinned kmod
dependency, userspace and recovery material. Check the revised file list,
manifest and world pin. Require the module to come from the matched
`kmod-mt76-core`, its only final owner. No force-overwrite, release
recipe change or handoff on a device is involved.

The SDK compresses each resulting tree; OpenWrt's source scripts then
assemble a temporary sysupgrade container. Read back the FIT, board marker,
metadata and the complete filesystem (paths, types, modes, contents and
symlink targets). The sole special file, dev/console, is represented with
a SquashFS pseudo definition, never created on the host. The public
images have all-root ownership and no hard links. Temporary images are
discarded. The JSONs compare the two arms under the same public userspace;
the common payload digest excludes only the APK database, script
archive and world file. Those are checked separately against each
arm’s actual package IDs. Timestamps are not a payload identity test.

This is not a full userspace rebuild. Do not deploy the rehearsal:
it retains the original public kmod feed (not this ABI), skips post-install
scripts and intentionally performs no release signing or device checks.
A second independent, optional-kmods-only index tests later installation
on the disposable readback copy. Request only the leaf packages. Require
the resolver to satisfy every dependency from this index or the already
installed base, without changing any existing payload. Neither index is
published or written into the target. Optional packages never enter the
measured images and their modules are not loaded.

## Full Filogic Linux configuration

Set the same environment and paths as above. Use a new directory, **not**
either compact tree. This lane imports only the SDK's hash-pinned Linux
`.config` as a feature baseline. It never imports any objects, module
sets, kernel package identities or prebuilt kernel. Rerun Kconfig and
check every enabled value, accounting for the external MT7915E selector
and four host Rust compiler probes. Keep all normal Kbuild checks:
the SDK cross compiler needs the standard target staging `usr/include`
directory even before headers are installed (Btrfs checks missing dirs).

```sh
set -eu
S=$(mktemp -d)
tests/openwrt-firmware.sh "$ARCHIVES/openwrt-981c978e.tar.gz" \
    "$ARCHIVES/linux-firmware-20260221.tar.xz" "$S/firmware" --sdk-config
for mode in c rust; do
    JOBS=4 tests/openwrt-build.sh "$ARCHIVES" "$S/$mode" "$mode" --sdk-config
    python3 -B tests/openwrt-pair.py record "$mode" "$S/$mode" "$S/$mode-proof"
    python3 -B tests/openwrt-image.py record "$mode" "$S/$mode" "$S/firmware" >"$S/$mode.json"
done
python3 -B tests/openwrt-pair.py compare "$S/c-proof" "$S/rust-proof" >"$S/kernels.json"
python3 -B tests/openwrt-image.py compare "$S/kernels.json" "$S/c.json" "$S/rust.json"
```

This explicitly opts into **Linux** feature coverage, not an OpenWrt
`world` build. Record the hashes of all in-tree modules in Kbuild order
before retiring each tree. Separately compare the actual preselected
and optional APKs (including external backports and mt76). Netconsole
and the PPTP helpers are optional, not preinstalled. Inspect the active
netpoll callback slot even though netconsole is not in the temporary
images. A matching export list does not prove a module is safe to load;
the profile has no symbol version CRCs. Keep each arm's own packages.
