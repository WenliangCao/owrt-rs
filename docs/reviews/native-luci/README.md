# Native LuCI: authentication and control slice

**Not a replacement image.** Base `4e099f8d93581a6b982babdff54588fa8ff59e05`.
[Decision](../../decisions/0049-native-luci.md) · [RGB results](visual.csv).
All identities and settings here were synthesized in volatile guests. No
router, account, dump, persistent disk or live WAN was used.

## Inputs and tested artifacts

| Input | SHA-256 |
| --- | --- |
| H, OpenWrt 25.12.6 Filogic AX3000T | 286dbbaf16588c22daeaf6dbc8ca02573a1c30fbeb8592e3ba58b865c8726043 |
| V, same device owrt-rs v0.4.1 | e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38 |
| OpenWrt 25.12.6 armsr armv8 generic kernel | 2b9ce48df5536e993ee691339057828488e4a31be9c2bb5d3f6120f1135fcbb0 |
| rust-std 1.100.1 wasm32-unknown-unknown archive | 8021de8ffd8f11cd1f745fc9ea3cb3f48f6f4de453684aea7fd6e6d75c37a1f1 |
| wasm-bindgen 0.2.130 x86_64-unknown-linux-musl archive | 9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f |
| www/cgi-bin/luci (594088 B, initial AArch64) | 863d014aa17981fc41b94b1cd13b839a16c7b47bbeadd113eea963e950532b48 |
| www/luci-static/rs/auto.css (685 B) | d8d8b853eb3be5aeb7860fa8178f26d5ce6d638b70547d3e8737fb357c3bdb12 |
| www/luci-static/rs/luci.js (23775 B, generated) | 6acc0e77adace596b7c099b5a38f3838187d08748038917d83acf8f2f7ac6ad5 |
| www/luci-static/rs/luci_bg.wasm (114859 B, initial) | f24290df0e511a08168a8f603faefbc15296b373a9fdc6e8a893c216b55c622a |
| www/cgi-bin/luci (594088 B, follow-up AArch64) | 66777bdb9d0dfdb8279877cc899274afb8da971976082496959c0b6f3f28ce44 |
| www/luci-static/rs/luci_bg.wasm (114930 B, follow-up) | d54a07be9da54631b4dd6d407741038e687413e751e98964a270c3298d0b91b7 |

These identify two noncanonical isolated Linux CI builds, not a reproducible
product release or compressed root-size comparison. With the verified
Filogic SDK toolchain, matching Rust targets, qemu-aarch64 and bindgen in CI:

```sh
cargo -V | grep huacnlee/cargo && make check-toolchain || exit 1
export STAGING_DIR="$SDK"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$TOOLCHAIN/bin/aarch64-openwrt-linux-musl-gcc"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER=qemu-aarch64
m=components/luci/Cargo.toml
w=components/luci/browser/Cargo.toml
for c in "$m" "$w"; do
  cargo fmt --manifest-path "$c" -- --check
  sh tools/cargo.sh clippy --locked --all-targets --manifest-path "$c" -- -D warnings
  sh tools/cargo.sh test --locked --manifest-path "$c"
done
sh tools/cargo.sh test --locked --manifest-path "$m" --example stage
sh tools/cargo.sh test --locked --bins --target aarch64-unknown-linux-musl --manifest-path "$m"
sh tools/cargo.sh build --locked --release --target aarch64-unknown-linux-musl --manifest-path "$m"
sh tools/cargo.sh build --locked --release --target wasm32-unknown-unknown --manifest-path "$w"
# ELF and WASM are the corresponding compiler artifacts (cargo --message-format json).
wasm-bindgen --target web --no-typescript --out-dir "$BINDINGS" --out-name luci "$WASM"
sh tools/cargo.sh run --locked --manifest-path "$m" --example stage -- "$V" "$ELF" "$BINDINGS" "$NEW_DIRECTORY"
```

10/10 host and 10/10 SDK/QEMU CGI tests; stage 1/1 host; fmt and Clippy
clean. Two browser poll lifecycle tests also pass on the follow-up host build.
The repository host job is not the following guest/browser lab. Its initial
inventory gate caught a missing nested manifest in Makefile, and its
positive-test gate caught the absence of browser host tests. The repository's example
coverage self-test also required selecting the stage example in rust-check.
All three issues are addressed without disabling checks. The unchanged CGI source did **not**
produce identical ELF bytes across these two build directories.

## Differential observations

Boot each public root separately as newc initramfs on QEMU virt, cortex-a53,
two CPUs, no drives or NIC. Mount proc/sysfs only in guest, use a temporary
Atlas hostname, GMT0, loopback and real ubusd, procd, rpcd and netifd. Compare
stock CGI with the new executable, never both as active dispatchers. Match
the same initial UCI files and cookie/CSRF flow in each fresh guest. Discard
the guest and all capability values. These are recorded experiments, not
checks automatically performed by the build commands above.

* V: 12/12 sorted response headers and status lines (normalize random
  values): anonymous, rejected, accepted, home, menu, overview, unknown,
  logout, stale, Chinese anonymous/rejected/accepted. Full authenticated
  menu JSON equal structurally (63 installed nodes). Not a claim that all
  menu targets work: 41 view actions are outstanding, along with the
  remaining overview and legacy action surface.
* H and V: **23/23 each**, including nine JSON payload comparisons per
  image. With HTTPS set in the CGI environment: rejected/no session 403,
  login 302 with secure HttpOnly SameSite=strict cookie, OPTIONS 200,
  wrong method 405, wrong CSRF 403, no changes 204, revert 200 (Atlas),
  checked apply 200 (Boreal), wrong capability 403, confirm 200, replay 204,
  unchecked apply 204 (Vega), seven RPC inputs (empty, malformed, unknown,
  injected session argument, read, list, mixed), logout 302, stale 403,
  denied RPC. Compare parsed JSON, status, transitions and on-disk fields;
  ignore random IDs, time stamps, boot trailer and independently interleaved
  “Unable to read firewall state” console messages (two in each H arm).
  No TLS handshake, packet filtering or service convergence inferred.
* V follow-up: two synthetic read-only roles (luci-base alone, or with
  luci-mod-status-index) matched 24/24 status observations and six parsed
  RPC replies. Reading the hostname succeeded, writing it was denied and
  the second read remained Atlas. Direct system and route requests were
  denied. Only the status role could open the overview. This compares
  menu response status, not menu body equality for these two roles.
* V real loopback HTTP: uhttpd listening on 127.0.0.1:8080 with root /www,
  CGI prefix /cgi-bin, /ubus. Both arms 403 → 302 → 200 home → 200 menu
  → 302 logout → 403 stale. All four requested assets (Bootstrap CSS,
  auto.css, bindings, Wasm) in the native arm arrived byte for byte.
  The server returns application/octet-stream for Wasm.
* Offline Chromium 156.0.8078.79, intercepted origin, actual CGI bodies and
  V assets, initial RPC fixture replies and LMO translations, no external
  requests. Four login states × two color schemes × 1366×768 desktop or
  390×844 mobile emulation at DPR 1. Await fonts, theme and password focus;
  finish finite animations, hide caret, compare every RGB pixel, labels,
  title and bounding boxes. After capture, use Enter on desktop or click
  on mobile and parse the intercepted POST with non-ASCII text, spaces,
  plus, ampersand and percent. Reference/reference and reference/native
  **16/16** each, zero changed pixels; equal geometry and titles. Repeated
  with both the measured Wasm MIME and application/wasm. The earlier dark
  run differed by up to 24 pixels (channel delta 1). Waiting on a module
  did not fix that; deriving initial colors from the same Bootstrap CSS
  before Wasm sets the theme did. The resource counts are not latency.
* Separate dashboard smoke exercise with fixture data: System, Memory and
  Storage, local time, collapse/reopen and polling pause/resume. After the
  follow-up change, hold one real browser request, pause then resume,
  release the old body, then return a distinct body on the next tick.
  The stale replacement was discarded; the fresh one was displayed.
  The login RGB CSV was unchanged with the new Wasm. Not
  pixel parity or a complete dashboard. Remaining gates include restricted
  accounts, all pages, recovery across disconnects, other browsers,
  update/rollback packaging, dependency accounting and AX3000T measurements.

Two deduplicated screenshots (each reference PNG identical to its candidate):
[desktop](screens/english-desktop.png) and [mobile](screens/chinese-error-mobile.png).
RGB hashes in the CSV refer to raw RGB, not PNG file bytes.
