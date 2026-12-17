# Native system migration: qualification protocol

Reference: main `4e099f8d93581a6b982babdff54588fa8ff59e05`, AX3000T AN8855
v0.4.1 (V) and official Filogic OpenWrt 25.12.6 (H). Only public ROMs and
synthetic configuration. No live router, firmware installation, network peer,
or recovery change. Noncanonical unprivileged x86-64 CI, Filogic SDK and
disposable arm64 Linux guests without storage or NIC. Canonical release and
physical device gates in [RELEASE](../../RELEASE.md) remain separate.

## Model before implementation

* Cost per DHCP helper = process startup(s) + text conversion + bus + actual
  work. The original ifstatus opens two ubus CLI processes and devstatus adds
  jshn; ipcalc invokes basename and does address arithmetic in ash. The first
  experiment (~3 min) measures process count, output bytes and A/A floor on
  unmodified H/V. Predict one executable per Rust invocation, no ubus/jshn
  subprocesses. Preserve separate lookup and method invocations, including
  reload-before-existence and up-after-failed-down. Do not retry mutations.
* Standalone static musl ELF fixed cost: 450–700 KiB from the current UCI
  and reload-config binaries. Compare one hard-linked image to one copy per
  applet, never count a shared ELF twice. Measure compressed delta relative
  to V, including recovery costs. Package ownership is independent of files.
* Bundle vs. correctness (~6 min): compare return code, stdout, stderr,
  side effects and caller results in a RAM guest. Reject collapsed phases,
  false success, stale state, and changed API ordering. Disclose and justify
  deliberate differences. Controls: transport loss, missing objects,
  malformed arguments, empty replies, /0, /31, /32 and addition overflow.
* LuCI (~10 min): first separate CGI rendering, DOM event handling and RPC
  latency. Login requires zero calls in a native HTML form before submission
  vs. at least cbi.js/luci.js and a view in V. Predict >=3 fewer client
  script requests, not a percent latency gain. Replay the original and new
  views in the same Chromium engine with stock assets. Compare light/dark,
  desktop/mobile, language and invalid login; check focus, Enter, click,
  request body and response headers. Reject screenshot-only substitutions.
* For timings, calibrate identical baseline vs. itself before alternating
  A/B/B/A; at least five blocks. Effects smaller than 15% or three times the
  repeat median absolute difference remain unresolved. Check one known delay.
  TCG is for integration, not router CPU, latency, boot or network claims.

Measure actual costs before prioritising more batching; stop tuning a layer
after two inconclusive rounds. Record failed trials and version identities.
