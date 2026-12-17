# LuCI processes: table, authorization and outcomes

[Decision](../../decisions/0055-luci-processes.md) · [Full matrix](matrix.csv)
· [Chinese](screens/v041-root-zh-0-0.png)
· [Mobile](screens/stock-root-en-1-1.png)
· [Read only](screens/stock-reader-en-0-0.png)

Isolated only. Base 7ae5473376437b6b9152d93f15770ac9d3ff9c91;
tested components/luci tree 37379cba21b94b04dbaddd4a88b8d40b6c5ec95f.
Use the [pinned public roots, SDK, kernel and build commands](../native-luci/README.md)
and [status fixtures](../luci-status/README.md). H is OpenWrt 25.12.6
AX3000T, V is owrt-rs v0.4.1. No router, host PID or user data.

## Build and payload

Noncanonical, isolated Linux CI: huacnlee/cargo 0.103.0-1 and Rust 1.100.1,
format, Clippy -D warnings, 16 rust-check, 9 repository contracts, 23 CGI
tests on x86-64 and the same 23 on Filogic SDK/QEMU, 9 browser state tests,
2 staging tests. The staging gate checks the version of luci-base; it does
not authenticate a tree or certify custom themes. Re-ran the
[log](../luci-logs/README.md) and reservation guest probes on H and V.

* AArch64 CGI SHA-256 7efb73dcd5a18d1736f3e3ec174b147a2e16016e2ab4f6dc81df67e293c9a461,
  Wasm d8c6d1a90277fc3e908805e8b1f919556fa6034cc8c19b6c34273da0eefa93ba.
  Versus the preceding isolated log build, ELF stayed 790,704 bytes,
  Wasm 280,692 → 296,237, generated bindings 34,877 → 36,688, CSS 685 → 685.
  These are file lengths, not compressed image or device performance.
* Earlier Rust experiment repeated buttons and labels per row. Under the
  same four-row English fixture, the new template changed root HTML from
  6,589 to 4,951 bytes, reader 5,101 to 3,548, **empty 4,032 to 4,730** on
  both roots (body only, outer whitespace stripped). Not comparing to the
  old JS shell, which fetches its data separately. In the live V trial,
  the three successful action responses were 2,769 / 2,726 / 2,683 bytes
  of JSON rather than HTML. The process list is dynamic.

## Frozen presentation, separate from live actions

1. In each RAM-only guest run the stock CGI and, separately, the staged
   candidate. For the reader grant only read on luci-base and
   luci-mod-status-processes; for the viewer only luci-base. Intercept
   **only** the guest BusyBox top invocation with [top.txt](top.txt).
   The actual getProcessList excludes its own row. Use zero bytes for the
   empty case. Capture both menus, responses, and the four resulting rows
   under synthetic sessions. Root and reader reached the page, viewer
   was denied by the native route. V also had the zh-CN catalog.
2. Replay in offline Chromium 156.0.8078.79. Use guest responses, public
   static trees and deterministic RPC results, not actual process actions.
   Supply the same snapshots on refresh. Simulate a successful command for
   root and permission denied for reader. For each profile, take two
   independent original captures before comparing the replacement. Use
   desktop 1366×768, mobile touch 390×844, DPR 1, light and dark. Wait for
   the table and fonts; finish finite animations. Suppress browser
   scrollbar chrome on mobile; require matching consecutive captures.
   Compare full-page RGB without cropping, masking or tolerances.
3. Final 32/32 matched (22,288,568 pixels, 1,272 element rectangles and
   matching tag/class/text, titles, equal PNG SHA-256 per row). Each
   screenshot above stores one copy of a matched pair. The original
   English mobile table slightly exceeds its viewport; the same overflow
   remains. In exploratory runs even two original captures occasionally
   disagreed at the last two columns of the rounded Kill buttons. An
   earlier build showed 32 pixels differing by at most one channel unit
   there. [Six more H mobile dark pairs](repeat.csv) on the final build
   with no browser scrollbar suppression gave one PNG hash across all 12.
   The comparison does not establish stability on every browser.
4. Desktop light populated cases: click columns 0, 0, 1, 2, 3, 3, 4,
   then each first-row action, then dismiss all three denials as reader.
   Compare row text/order, header directions, buttons and alerts after
   each step. The matrix's 93 comparisons comprise 32 initial, 35 sort,
   15 action, 6 dismissal states and **5 synthetic argv lists**, not 93
   screenshots. All matched. The original can interpret a benign bold
   tag in a command as markup; Rust intentionally displays it literally.
   A regression test also covers a closing script tag. This exception
   is outside the frozen pixel set.

## Browser through live guest uhttpd

Use a fresh no-NIC, no-disk ARM64 guest per arm. Keep three disposable
sleep children (3611, 3612, 3613 seconds) of the test supervisor. Only
accept the three corresponding PID/action pairs; do not target services.
Forward dynamic Chromium requests over a serial bridge to guest loopback
uhttpd. Supply static files from the pinned roots. For the original JS
reader additionally grant read on unauthenticated and luci-mod-status-routes
to exercise the existing session/access and file.exec path, **no writes**.
Use the same groups for the replacement. Log in directly at the processes
page and use the real session, rpcd and file plugin.

| Public guest | Page | Read-only attempts | Owner clicks, actual child wait status |
| --- | --- | --- | --- |
| H | original | 3 denied, 3 alive | 129 / 143 / 137 |
| H | native | 3 denied, 3 alive | 129 / 143 / 137 |
| V | original | 3 denied, 3 alive | 129 / 143 / 137 |
| V | native | 3 denied, 3 alive | 129 / 143 / 137 |

On both native arms, before the owner clicks, a bad token, duplicate
token and query shadow returned 403; duplicate PID, duplicate signal
and unknown signal returned 400. All three children remained alive.
For the three valid operations, the corresponding row disappeared.
Original login logged a pre-auth uci/get access denial; it did not prevent
the tests. A narrower synthetic original reader without session/access
had earlier seen a session-expired modal. Do not extrapolate these
observations to arbitrary ACL combinations.

V native omitted the old LuCI CGI, JS and ucode runtime. H retained the
stock rpcd modules. Neither outcome retires file.exec, BusyBox top,
the kill executable or other ucode consumers. No claim of process
identity stability across PID reuse or exactly-once delivery after
an ambiguous transport failure. Lost responses must not be retried.

## Remaining acceptance (not run)

On a separately authorized disposable AX3000T, use a recoverable isolated
candidate matching the pinned assets. Compare the same original/native
flows with expendable children only, including a child that exits before
a click. Verify authorization, fresh readback, no second command after
a lost reply, service continuity and a second session's view. Compare
cold and warm page/refresh bytes, wall time, daemon CPU and peak memory
at the same process counts. Reject any unexpected target or privilege
change. Withdraw the isolated candidate, restore the original tree,
verify the original login and process view again. No daily WAN use.
