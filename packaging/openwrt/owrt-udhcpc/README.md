# Optional udhcpc for 25.12.6 / Filogic

The base package installs **only a separate client** at `/usr/sbin/udhcpc-rs`
(plus APK bookkeeping). The second package is an explicit OpenWrt
`ALTERNATIVES` selector for `/sbin/udhcpc`. Neither is included in the
default product. No firmware manifest, C fallback store, BusyBox
configuration, boot entry or WAN callback is replaced. Do not select this
on a different applet profile, a non-Ethernet link or a machine with a
competing udhcpc alternative without first validating its contracts.

## Build and verify offline

Use a **fresh** official OpenWrt 25.12.6 mediatek/filogic SDK on Linux x86_64,
ordinary OpenWrt build prerequisites (including GNU awk, rsync, ncurses
headers), the repository-pinned Rust + huacnlee Cargo, the installed
`aarch64-unknown-linux-musl` standard library, cached locked dependencies
and `qemu-aarch64`. No target access, sudo, target-dir override or cache
cleaning is needed. The SDK build directory, checkout and scratch directory
must be writable and space-free. Do not run these commands against a live
filesystem.

Inputs:

- [SDK](https://downloads.openwrt.org/releases/25.12.6/targets/mediatek/filogic/openwrt-sdk-25.12.6-mediatek-filogic_gcc-14.3.0_musl.Linux-x86_64.tar.zst),
  SHA-256 `1c04ac47bdfc361d6aab299eb520d570e368013dedcb8d29cf39dc7168ae642e`.
- [Published v0.4.1](https://github.com/WenliangCao/owrt-rs/releases/download/v0.4.1/openwrt-25.12.6-mediatek-filogic-xiaomi_mi-router-ax3000t-squashfs-sysupgrade.bin),
  SHA-256 `e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38`.
  Only the public root member is read. No private device files are inputs.

From the repo root, set `SDK_ARCHIVE` and `RELEASE_BIN` to those two verified
local files, `WORK` to an **empty, non-tmpfs** absolute path (APK user mode
needs a persistent staging filesystem), with several GiB free:

```sh
set -eu
umask 022
REPO=$PWD
SDK="$WORK/sdk"
mkdir "$SDK"
tar --zstd -xf "$SDK_ARCHIVE" --strip-components=1 -C "$SDK"
tar -xOf "$RELEASE_BIN" sysupgrade-xiaomi_mi-router-ax3000t/root > "$WORK/root.sq"
mkdir "$SDK/package/owrt-udhcpc"
cp packaging/openwrt/owrt-udhcpc/Makefile "$SDK/package/owrt-udhcpc/"
printf '%s\n' CONFIG_PACKAGE_owrt-udhcpc=m CONFIG_PACKAGE_owrt-udhcpc-use=m > "$SDK/.config"
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 SOURCE_DATE_EPOCH=1797183449
make -C "$SDK" defconfig
make -C "$SDK" package/owrt-udhcpc/compile V=s -j1 \
  V1_CARGO="$REPO/tools/cargo.sh" \
  V1_CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" \
  V1_RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
  OWRT_COMPONENTS_SOURCE="$REPO/components"
(
  cd "$WORK"
  sha256sum "$SDK"/bin/packages/aarch64_cortex-a53/base/owrt-udhcpc*.apk > apks.sha256
  python3 -B "$REPO/tools/udhcpc/package_check.py" "$SDK" "$WORK/root.sq"
  sha256sum -c apks.sha256
)
```

This is a non-default SDK package target, **not** `make image`. Build
artifacts are under `bin/packages/aarch64_cortex-a53/base/`. The checker
verifies the stock root, BusyBox and OpenWrt function hashes, inspects the
two local APKs and exact payloads, and operates in an automatically removed
temporary root. Host apk-tools 3.0.5 uses `--root`, no network/cache/scripts
and user-mode add. The local unsigned-build allowance is for this temporary
fixture only. Inventory must be 165 → 166 → 167 → 166 → 165. It independently
runs only the pinned `update_alternatives` function (not an init or package
script) against the staged tree at the same install/pre-remove points.
QEMU runs the selected guest program with argv[0] `udhcpc` explicitly, never
following a guest-absolute symlink on the host. A help and rejected-config
check are **not a lease test**. Repacked XZ sizes include the changed APK
database, not device flash blocks, a release image or a sysupgrade. Treat
the byte delta as one observation, not an acceptance threshold: permission
masks, build metadata and the database can change it. Use a private SDK
output or immutable copy for the whole check; never rebuild into the same
directory concurrently. Discard results if either APK digest changes.

## Selection and rollback contract

- With `owrt-udhcpc` only, the PATH lookup for `udhcpc` still reaches the
  BusyBox applet. The selector `owrt-udhcpc-use` requires that base package.
  Installation changes the choice for **future starts only**. Existing
  processes and leases are not transferred or restarted. Never run two
  clients on one WAN. Explicit `/bin/busybox udhcpc` still selects stock.
- In an individually authorized maintenance window with a verified
  independent recovery path, remove the selector **first** to switch future
  starts back to `/bin/busybox`. Confirm `/sbin/udhcpc` resolves to the stock
  applet before removing the optional base. The restored absolute link is
  equivalent to the original `../bin/busybox`, not textually identical.
  Coordinating the supervised stop/start belongs to that window. Do not
  unlink a running client's only recovery path or rely on WAN connectivity
  for recovery. No fallback daemon races the current lease owner.
- This controls **client selection**, independent of the original vs Rust
  callback selected by the event-layer package. Both producers honor
  `-s /lib/netifd/dhcp.script`. There is no dependency on a second protocol
  client or on an unpublished Rust library. See the [evidence and remaining
  device gate](../../../docs/reviews/udhcpc/README.md).
