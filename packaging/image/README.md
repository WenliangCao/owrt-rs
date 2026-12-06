# Native eleven-component image

## 0.4.1 additions

- `dnsmasq_build` is the mainline dnsmasq (`manifests/dnsmasq-pgo-frozen-v041.json`),
  trained with the v0.3.3 scenes and seed; receipts in `docs/reviews/v041-dnsmasq-pgo/`.
- Platform files add `/etc/owrt-dnsmasq-resilience.conf` (`enabled=1`) and
  `uci-defaults/08-owrt-dnsmasq-resilience`, which adds it to the dnsmasq jail
  mounts once. The keep list carries the file across upgrades.

## 0.4.0 additions

`native-25.12.6.json` now also carries the MT7981B platform work:

- `kernel_module_overrides`: `mt76.ko` is rebuilt by `tools/ci_build_mt76.sh`
  in a fresh copy of the pinned SDK from the exact OpenWrt release sources plus
  `packaging/kernel/mt76/patches/910-…` (WED/NPU A-MSDU orphan flush). Prepare
  checks the stock and replacement hashes, the patch hash, and that vermagic and
  depends equal the stock module's. The control-plane package replaces
  kmod-mt76-core's file. The patch is inert unless WED or NPU is active, so
  `owrt-s4 off` is the rollback; owrt-recover-c keeps its control-plane scope.
- Platform files from `packaging/image/mt7981b/`: the datapath tuning
  (5 GHz AP rx-gro-list off, Wi-Fi IRQ on CPU1) and `owrt-s4`
  (HFO + WED + P1l EDCA, `on [p1l|stock]` / `off`, default on), with their
  boot links and a keep list for `/etc/owrt-s4.conf` and `/etc/modules.d/mt7915e`.
- `ethtool` joins the pinned official package substitution.

See [the research log](../../docs/platform/mt7981b/RESEARCH_LOG_20261204-05.md).

The current stable Latest is **v0.3.3 / OpenWrt 25.12.6**. Its
`native-25.12.6.json` fixes the standard executable paths, original file owners
and exact stock hashes for the AX3000T image. The original packages continue to
supply configuration, libraries and execution-plane helpers. The accepted
dnsmasq init script and ubus ACL are the only two integration-file replacements;
their original and replacement hashes are pinned in the image specification.
`owrt-control-plane 0.3.3-r1` owns eleven executable paths and these two files through APK v3 `replaces`
and `replaces-priority`; its stock package dependencies are pinned to the
versions whose recovery copies were verified. The older `owrt-*` switch packages
conflict with this package and are excluded from the final image. The historical
`native-25.12.5.json` and its source/profile/ELF identities remain unchanged.
The same published image passed canonical rebuild, offline qualification and
configuration-preserving deployment. The first 20-minute observation passed
60 of 61 health samples, with one DNS query timeout whose cause remains unknown.
Continued observation then completed 61 consecutive passing samples spanning
20 minutes; the temporary rollback guard was removed. No additional physical
power-cycle or long-term stability test was performed. See the
[build record](../../docs/reviews/V033_RELEASE_20261023.md) and
[deployment record](../../docs/reviews/V033_DEPLOY_20261023.md).

The eleventh program is scoped `odhcpd-rs` at `/usr/sbin/odhcpd`. Its original
`odhcpd-ipv6only` package still supplies init, defaults and `odhcpd-update`.
The exact accepted SDK ELF is pinned like the other programs. Historical
native-ten manifests and complete twelve-file recovery sets remain supported.

## Historical v0.3.0 qualification

The release target in the following historical record was v0.3.0 because it added a new component. The user
authorized one idle/Renew fix and one limited device comparison; both metrics
passed. The recipe now pins SDK ELF
`589226a178668c0e53fa8db5ff726e2b4e69464f9521355fad229b1862c3043e`
from source `162d9ba8`, SDK CI `39122603394` (802936 bytes, static).
The final full device gate has passed all ten metrics: 39 of 40 formal pairs
improved, one Renew pair was within calibrated noise, and none regressed.
The image build, finite client trial, flash and publication are authorized and
pending. No further performance rounds or product optimization are planned.
See the [full comparison result](../../docs/reviews/ODHCPD_FINAL_FULL_AB_RESULT_20261018.md).
The earlier image CI `39123811190` (source `346470cd`) was cancelled before this
gate; a new v0.3.0 image build will use the same version and SDK reference.
PR #1 remains draft; production is unchanged at v0.2.3 with C odhcpd.
See the [limited comparison](../../docs/reviews/ODHCPD_IDLE_RENEW_RESULT_20261018.md).
The [first batch's stop result](../../docs/reviews/ODHCPD_DEVICE_AB_RESULT_20261018.md)
and the earlier two-metric PASS retain their original scope and evidence.
Existing v0.2.4 candidate images, measurements
and qualification reports keep their original versions and hashes; they are not
renamed or treated as v0.3.0 build evidence.

## Current build and recovery contract

The canonical workflow builds the existing SDK artifacts and runs
`tools/ci_build_dnsmasq.py` with the unchanged, accepted dnsmasq SDK recipe, then
`tools/ci_integrate_image.sh`. It creates one native APK and rebuilds the image
from the pinned original stock image with the official services enabled and without boot-enable flags,
trial collectors or per-component activation scripts. Final deliverables are
under `work/native/out/`; `work/out/` contains intermediate build evidence. Final assembly uses an offline APK install and the exact ImageBuilder squashfs, sysupgrade-tar and fwtool tools. It never resolves rolling feeds for the final rootfs. Four Chinese catalogs are rebuilt from the pinned matching LuCI source, checked against production hashes, and delivered as four ordinary translation APKs.

The dnsmasq build locks each version's frozen source, shared-platform, toolchain
and recipe inputs by their digest (231 inputs for v0.3.3).
`dnsmasq-build-manifest.json` records the fresh CI ELF, static PIE
checks and its comparison with the previously accepted SDK ELF. A different
canonical-host ELF does not inherit runtime qualification merely from matching
source; final image acceptance is a separate gate. The intermediate standalone
dnsmasq APK is audited but not installed into the final rootfs or released for
live installation. The unified package depends on the original dnsmasq package
for its configuration, users and unchanged helpers.

From v0.2.2, the other nine programs also carry individual reference ELF hashes.
Every canonical image rebuild must reproduce every qualified binary. v0.3.0
adds the functionally qualified odhcpd reference without changing the other ten. The
DNS product commit and packaging epoch remain distinct from the final image's
build commit, so report/version changes do not retrain PGO or change its inputs.

Upgrade the complete firmware using sysupgrade with selected configuration
retention. The native APK is an image construction input, not a supported live
PID1/bus upgrade mechanism. Do not mix it with the old layered deployment tools.

Keep `owrt-control-plane` installed, including after staging C recovery.
`apk del owrt-control-plane` does not restore the installed stock packages:
apk 3.0.5 removes all thirteen replaced paths, their thirteen recovery copies,
and `owrt-recover-c` itself. This includes `/sbin/procd`, so a subsequent boot
has no PID 1 executable. The independent v0.3.0 review reproduced this in four
isolated copies of the exact image, with package scripts enabled. Removing the
package is not a rollback procedure; use the complete recovery operation below
or an explicitly authorized whole-image replacement. A failing pre-deinstall
script is not an uninstall guard: this apk version continues purging files
after that script fails.

On first migration, `05-owrt-native` removes the old log/rpcd/uhttpd disable
commands from sysupgrade's generated `10_disable_services`. These names now
start Rust. It records `native-nine-v1` in `/etc/owrt-control-plane-layout`, which
the package's keep.d entry preserves. Later native-to-native upgrades therefore
honor the user's service-disable choices. The v0.2.0 ten-component layout keeps
this migration marker's name; it is not a component-count assertion. No trial
collector is added.

`owrt-recover-c` verifies all eleven stock recovery programs plus the exact stock
dnsmasq init script and ACL under `/usr/libexec/owrt-stock/`, prepares all thirteen
replacement files with their original modes, and stages them at
their standard paths. It leaves reboot to the operator and works from failsafe
after `mount_root`. `/rom/sbin/procd` is Rust in this image and is not a C recovery
source. Factory reset discards overlay changes, including a staged C recovery,
and restores the image's Rust defaults.

Image assembly and offline checks never authorize flashing a physical router.
Firmware installation still requires the project's explicit request and recovery
gate. Hardware boot, Wi-Fi and actual configuration migration remain deployment
acceptance checks.
