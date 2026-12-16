# Scheduled Tasks save and reload boundary

Both pinned original LuCI JavaScript pages (OpenWrt 25.12.6 and OWRT-RS
v0.4.1) were run with inert DOM and RPC adapters. Each completed five cases:
normalization of CRLF and outer whitespace, a failed write with no reload,
a failed reload after a successful write, a blank draft, and nonbreaking
whitespace. A successful write replaces the original textarea with the
normalized text before attempting exactly one `/etc/init.d/cron reload`.
The original reports a reload rejection as a generic save error even
though the file is already written; the candidate labels these outcomes
separately and does not retry the write.

The same hosted Rust CGI build now checks the rendered revision and token,
decoding the URL-encoded POST with the production request reader, checking
read-only and query/body separation, writing and reading back the bytes,
then recording the fixed cron reload. The test checks a reload timeout
with a new authoritative revision, a refresh reading the normalized text,
rejection of the stale page without any write or reload, and a fresh
successful submission. Its recorder accepts only the crontab path and the
single fixed reload command with the current synthetic session.

No real crontab is opened, scheduled jobs are not run, and this is not a
browser, target Wasm, or native cron registration acceptance result.

## Same-build ARM/QEMU and Chromium follow-up

Product source: `7e4a7e3cfeed9fc3aa579bda16f8faba75a57130`. A separate
isolated Linux build used rustc 1.100.1, huacnlee/cargo 0.103.0-1, the Filogic
25.12.6 SDK for AArch64 musl, and wasm-bindgen 0.2.130. The Wasm standard-library
and bindgen archives matched the [input pins](../native-luci/README.md).
The [existing stage example](../../../components/luci/examples/stage.rs)
accepted the three outputs against the original OpenWrt 25.12.6 root.

| Output | Bytes | SHA-256 |
| --- | ---: | --- |
| ARM64 CGI | 2,298,152 | `4fdc73b43b909187be1c50448a0c472054604ab180880614cd8dcf6aa0ec8c5d` |
| JS bindings | 79,695 | `0bcdcbcd2011bcdabeeeeb196b08932573513b48358c61935975c3bb317f0099` |
| Browser Wasm | 2,043,237 | `6db09c63ca5fc588dadf046f2ad4e15e60f9191d684b67c1f8a181821dddae64` |

A disposable ARM guest used the pinned 25.12.6 armsr kernel, a synthetic
uncompressed newc root, real stock ubusd/rpcd/uhttpd, and a loopback-only
HTTP listener. QEMU 10.0.13 was run with no NIC or persistent drive;
a serial transport relayed requests to guest loopback. Chromium
156.0.8078.79 on the host was restricted to the test's own loopback
origin. All identities and crontab text were synthetic. The guest
`cron reload` was a one-argument recorder, not a scheduler.

Observed: anonymous GET 403; valid login; click the visible System menu
and Scheduled Tasks entry; read initial crontab through the textarea;
edit whitespace and two comment lines; click Save after Wasm readiness;
POST 200 with `reloaded: true`; document refresh showed the two normalized
lines; direct guest read compared every byte and found exactly one reload
record. The actual HTTP-delivered JS and Wasm both matched the hashes
above. Stock uhttpd did not attach `application/wasm`; bindgen's
non-streaming fallback was observed and succeeded. This is one browser
flow on the unmodified product source SHA, not full LuCI coverage,
hardware acceptance or a size/performance comparison.

A second Chromium run on the same binaries opened a second tab before the
first save. After the first tab succeeded, the still-open second tab's
Save returned 400. Refreshing both tabs displayed the first saved text,
the guest bytes were unchanged, and the reload recorder still held
exactly one record. This is a browser check of the optimistic revision,
not serialization against other processes that modify the crontab.
