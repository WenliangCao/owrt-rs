# LuCI system and kernel logs

[Decision](../../decisions/0053-luci-logs.md) · [Matrix](matrix.csv) ·
[System log](screens/v041-alias-en-0-0.png) ·
[Kernel log](screens/v041-dmesg-zh-1-1.png)

Isolated only. Base 63511dc204052d73196eea831888558d2fce5779,
tested components/luci tree e593a379281920f4b57eb22f6d1cdb24c0c1f403.
Use the [pinned H/V roots, kernel, SDK and build](../native-luci/README.md)
and [status lab setup](../luci-status/README.md). H is official OpenWrt
25.12.6; V is owrt-rs v0.4.1. No router or user logs.

## Build and integration

Noncanonical isolated Linux CI (huacnlee/cargo 0.103.0-1, rustc 1.100.1):
format, Clippy -D warnings, 9 repository contracts, 16 rust-check cases,
21 CGI tests on x86-64 and the same 21 via SDK/QEMU, 9 browser state tests,
1 staging test, release Wasm. In that environment additionally run:

```
sh tools/cargo.sh build --locked --release --target aarch64-unknown-linux-musl --manifest-path components/luci/Cargo.toml --example logs --example reservations
```

| Output | Bytes | SHA-256 |
| --- | ---: | --- |
| CGI and hardlinked wrapper (count once) | 790704 | 15422ef4729f9c46fef70c1189d7500eedcee0fff05c11da96650b4029b3c684 |
| auto.css | 685 | d8d8b853eb3be5aeb7860fa8178f26d5ce6d638b70547d3e8737fb357c3bdb12 |
| luci.js (generated bindings) | 34877 | 2b45eff7b887246db4f3d6819fc4e0d437fb962570e28d6d062a2f0f873c928b |
| luci_bg.wasm | 280692 | c0feb6438ae883c273e9d596d56dbbea0c6e02e317da1dd429ad1e34a77d3808 |

In each disposable ARM64 guest (no drive or NIC) use the same guarded
status-lab files and session setup. Keep /native/luci-rs, put the logs
example at /native/logs, move /usr/libexec/syslog-wrapper aside and
hardlink /native/luci-rs to that name. Original H and V wrapper SHA-256:
771aa3945463b07993e30762a2ee39376b710816e4ee317a101005b98b8e57a6.
Before starting rpcd, add two synthetic login sections: reader and viewer
both use the disposable guest's root password reference and list read
luci-base, only reader also lists read luci-mod-status-logs. Write the
single line `fixture: line with <x> and ampersand &` including final LF to
/tmp/view.log. Stage (do not commit) system.@system[0].log_file=/tmp/view.log.
Start the services and logd; wait for the log object and send two logger
markers (daemon.notice and user.err). Run /native/logs.

* H and V passed: alias reached syslog, root and read-only reader each saw
  two ring records, the exact file bytes and a real kernel marker. Each
  rejected a bad token, two source/route mismatches and a fractional count.
  Viewer denied on alias and both children. A separate direct CGI sweep
  per profile returned 6 × 200, 6 × 400 and 9 × 403 over 21 probes.
* With both original and new wrappers on both roots, cmp matched four
  files each (space in name, empty, binary including NUL, symlink to that
  binary). Reverting the option exposed both markers via logread.
* Re-ran reservations on H and V, including competing edits and isolation;
  re-ran V checked and unchecked browser apply, checking persistent IPv4.
* V, independent live path: Chromium to serial bridge to guest loopback
  uhttpd, real login, CGI, ubus, cgi-io and kernel; static assets supplied
  from pinned trees. Tested original and replacement each with logd and
  separately without logd but with the staged file. All four passed:
  load, daemon filter, invert, text and inverse, kernel tab, Linux version
  marker, lower bound 9999999 and inversion. Replacement succeeded without
  the old LuCI CGI, JS or ucode runtime. That proves **these flows only**:
  V rpcd still reads version.uc and zoneinfo.uc as data. It does not prove
  metadata parity when those files are removed. H retains its rpcd plugins.

## Controlled visual differential

Distinct from live integration. Use Chromium 156.0.8078.79, Europe/Berlin,
DPR 1, light and dark, 1366x768 and touch 390x844. Replay the same guest
CGI/menu and status-lab captures with original JS versus CGI + Rust/Wasm
using original theme, icons, fonts and language files. Remove only the
guest diagnostic line "Unable to read firewall state - do you need to start
the firewall?" from serial output before decoding. Test /admin/status/logs
(alias) and /admin/status/logs/dmesg, en-US on both profiles and zh-CN
on V. Supply log.read entries (source 1, IDs from 186, milliseconds
1797290379961 plus first column, second column priority) and corresponding
projected time and display text to the native browser:

```
0    29   lab: an alpha message
16   11   lab: the beta marker
200  30   netifd: WAN <a>&'"
450  36   lab: auth beta
900  5    kernel: alpha daemon.err
1000 126  init: </textarea><i>masked</i>
1100 191  lab: μ漢字 🦁
```

For kernel output supply these nine lines ending in LF:

```
<6>[    0.000000] alpha boot
<7>[    1.112334] beta trace
<c>continuation
<3>no timestamp
bare
<1>[    2.330000] alert <x>
<4>[    3.333333] alpha notice
<4>[    4.000000] Case
<0>[   11.000000] urgent
```

After alpha appears, settle 430 ms, hide caret and disable animations;
capture full page and compare two reference runs before comparing the
candidate. 24 stable initial views, 0/16,538,976 different RGB pixels,
0/624 differing tag/id/text-prefix or rectangle records (header, alerts,
tabs and entries, h2, sections, labels, buttons, textarea, selects,
inputs and footer), equal titles. Matrix hashes cover the initial PNGs.
An earlier mobile mismatch (14 rectangles) caught a missing bottom
margin on the upper-bound field. Restored that and the loading transition.

Compare the initial textarea value on all views. On the six desktop light
views, pause polling and also compare value and rows after each edit:

* System: daemon, invert facility, info, invert level, beta, invert text,
  clear text, invert text, 3 rows, clear rows, any facility, invert facility.
* Kernel: from 1.0, to 3.5, invert range twice, severity 4, invert severity,
  reverse, clear from, clear to, alert, invert text, clear text.

All 96 states matched. Click both scroll buttons and verify polling can
resume. These are not 96 screenshots. Real log floods, memory ceilings,
rotation, malformed data, transport interruptions, other browsers and
all other routes are outside this result.

## Physical gate (not run)

Only after a separately authorized disposable installation and recovery
path: use identical V/stock defaults and the same browser to compare
baseline, staged replacement and withdrawal. Replay synthetic logger
markers, burst and rotate a temporary log, pause and resume, check kernel
filters and permission loss, then confirm both original paths restored.
Compare bytes transferred, first useful line latency, idle and burst
CPU/RSS on the same board. Stop on disclosure, missing markers, stalled
UI or service loss. Delete synthetic inputs and restore the original
image/configuration; budget 30–45 minutes excluding recovery. No hardware
speedup or default-change recommendation follows from emulation.

## System log row limit input parity

The two original `tools/views.js` files were evaluated with a synthetic
number input and an inert LogRead RPC recorder. Each made 10 calls: initial
1000, then the input strings empty, 0, 15, 1000, -3, 7.8, 1e3, 1E-3 and .5.
The originals pass 1 for both exponent forms and a null count after
JSON serialization of NaN for empty and .5. The Rust client preserves the
decimal prefix and the existing signed 32-bit RPC bound, rather than
interpreting the exponent or sending an explicit zero for .5. No log
daemon or physical device was used.
