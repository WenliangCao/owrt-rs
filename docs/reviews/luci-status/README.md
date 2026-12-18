# LuCI: status overview and session edits

[Decision](../../decisions/0052-luci-status.md) · [RGB matrix](matrix.csv) ·
[Desktop](screens/en-desktop-light.png) · [Mobile](screens/zh-mobile-dark.png) ·
[Actual review dialog](screens/changes.png)

Isolated only. Based on 9ba1b86c0c4f672e65fda48c4afa6d95b360f5bb;
tested components/luci Git tree 9921c7acea8d959c295d398fa77807f35de5854d.
The public H (OpenWrt 25.12.6) and V (owrt-rs v0.4.1) roots, guest kernel,
Filogic SDK and browser build recipe are [pinned here](../native-luci/README.md).
No real router, hypervisor NIC, persistent disk or private captures.

## What ran

Noncanonical isolated x86-64 Linux CI, huacnlee/cargo 0.103.0-1, rustc
1.100.1. Format, Clippy (-D warnings), nine repository contracts, 16
rust-check cases, CGI tests 18/18 host + 18/18 SDK/QEMU, browser state
5/5 host, stage 1/1 host. Same build commands as the linked recipe plus:

```sh
sh tools/cargo.sh build --locked --release --example reservations \
  --target aarch64-unknown-linux-musl --manifest-path components/luci/Cargo.toml
```

| Artifact | Bytes staged | SHA-256 |
| --- | ---: | --- |
| CGI | 725160 | a8970dca78ef788d77d267c72a8b85677f11cca9c3011e1fdf56943c0bc7a00e |
| Wasm | 253295 | 9ffb4575e2213fafced2202e584c07b4c04bff7978f65a75c77721f56fbc87dd |
| generated web bindings | 33696 | 4a507ccef0851ed8c495f3e844f63587ae5fac865337e18224fb25cca65cc8a6 |
| auto.css | 685 | d8d8b853eb3be5aeb7860fa8178f26d5ce6d638b70547d3e8737fb357c3bdb12 |
| reservations (test only) | 0 | 3fb84856225da968f59e549bfb49af3046105d0491e9cd172e3558abe2b3c3f1 |

1,012,836 raw bytes, not an installed or compressed image delta. No new
crate or daemon. The bound DOM APIs still require generated JS. These are
artifact IDs, not a reproducible release or timing claims. The following
guest and browser experiments are separate from the GitHub host job.

## Replay the CGI contract

Use fresh disposable newc roots, one per arm. With the pinned armv8 kernel:

```sh
qemu-system-aarch64 -machine virt -cpu cortex-a53 -smp 2 -m 256 \
  -accel tcg,tb-size=16 -nodefaults -display none -monitor none \
  -serial stdio -nic none -no-reboot -kernel "$KERNEL" -initrd "$RAM" \
  -append 'console=ttyAMA0 rdinit=/init quiet panic=1 owrt_trial=1'
```

* RAM guest only: add console/null/random/urandom/zero/kmsg device nodes;
  mount proc and sysfs. Populate /etc/disposable-integration with the single
  line `ram` (LF). Set kernel and UCI system hostname Atlas, timezone GMT0.
  Use a dummy root account with an empty password **only in this guest**.
  Keep stock rpcd ACLs. Create /tmp/hosts and empty /etc/config/wireless.
  From [status-lab](../../../components/luci/examples/status-lab), install
  network and firewall into /etc/config, append dhcp.append to the image's
  /etc/config/dhcp and copy board.json to /etc and dhcp.leases to /tmp.
  The uplink uses loopback. These addresses do not provide connectivity.
* Create runtime directories /var/run/{ubus,rpcd}, /var/{lock,log,state}
  and /tmp/{initd,rcd,.uci,resolv.conf.d}. Start /sbin/ubusd, procd with
  `-I /tmp/initd`, rpcd and netifd. Wait for session, uci and
  network.interface.loopback. Place the two AArch64 test executables at
  /native/luci-rs and /native/reservations. Run the latter with no args,
  require exit zero and discard the VM. The [Rust driver](../../../components/luci/examples/reservations.rs)
  refuses a different fixture and never applies changes.
* On both H and V: wrong/query/duplicate tokens 403, already reserved
  400, disappeared address pair 404; zero staged effects. Simultaneous
  IPv4 submissions returned 200 + 503; late repeat 400. Forged form name
  and address did not replace lease contents. Session journal 0 → 4 → 9 →
  0 after IPv4, IPv6 then revert; second session 0, file byte-identical.
  Separate viewer login (read luci-base + luci-mod-status-index only):
  zero controls and POST 403 versus four controls for root on H and V.

### Dependency deletion experiments

Build each reduced RAM root from scratch. Omit the stock CGI, peeraddr
script and all 91 original static JS files. Retain CSS, icons and catalogs.
V also omitted /usr/bin/ucode, libucode.so*, /usr/lib/ucode/*,
 /usr/share/ucode/*, /usr/share/rpcd/ucode/*, /usr/libexec/owrt-stock/*
and /usr/lib/rpcd/{luci,ucode}.so. The guarded trial and a fresh checked
browser flow below both passed. No original JS imports were permitted.
This does **not** establish that unrelated init or wireless scripts can run.

H with /usr/share/ucode/luci/* removed failed: C rpcd could not import
luci.sys, version or zoneinfo; four controls were missing. Retaining
sys.uc, version.uc, zoneinfo.uc plus the runtime and C rpcd plugins
restored the guarded trial. No claim that H is interpreter-free.

## Browser measurements

**Frozen data, actual pages.** Load original CGI HTML + original modules
and Rust CGI HTML + generated bindings/Wasm on an intercepted isolated
origin. Record synthetic guest replies to the status reads with ubus
monitor, key by object/method and config, file or device; supplement with
the original-only reads (e.g. board JSON and protocol handlers). Replay
those values to the original, not a rendering model. No session credentials
or monitor dumps in this repository. The monitor's own malformed trailing
remove record is not a panel response. H's unrelated missing-firewall-state
diagnostic was separated from stdout. Simulate a permitted session for
this layout experiment, return code 4 for unavailable UCI packages as
observed in guest, and enumerate all nine installed includes. Serving an
empty success instead falsely activated the upgrade prompt.

Chromium 156.0.8078.79, device scale 1, 1366×768 and touch 390×844, light
and dark; H English, V English and zh-CN. Static assets identical between
roots; H has no installed Chinese catalog. Wait for fonts and finite
animations, hide caret, capture full page. Require two original captures
first to agree on RGB and geometry. Compare candidate RGB pixel by pixel,
plus tag/id/first 55 innerText characters and x/y/w/h of rendered
`header,.alert-message,h2,.cbi-section,.cbi-section h3,.cbi-section td,footer`.
12/12 stable A/A, 0/21,340,824 changed RGB pixels A/B, 0/912 differing
records. [Per-pair PNG hashes](matrix.csv) matched; only one copy of each
illustrated pair is saved. Kernel time, memory, leases etc. are not constants
across boots, so fresh captures need their own reference.
Visible: System, Memory, Storage, Port status, Network, DHCP leases.
Mobile geometry caught the difference between the requested page path and
its resolved action. Chinese plural tooltips needed the indexed LMO key.

**Unfrozen interactions.** V, separate fresh root per original/candidate ×
checked/unchecked arm (4/4). uhttpd on guest loopback: `-f -p 127.0.0.1:8080
-h /www -x /cgi-bin -u /ubus`. Chromium sent each dynamic request through
a restricted serial bridge to that HTTP server, including cookies, body,
method and query. Static files were served directly from the pinned trees;
the original checked arm also invoked its actual peeraddr helper. Login via
Enter, require 302 and correct Location, navigate explicitly to that target
when the intercepted redirect leaves a blank page. Automatic redirect is
not established by this harness. The original printed a pre-login uci/get
access error but continued.

1. Hover the first control, pause polling, click IP twice; expect .30/.31/.32
   then reverse. The existing .31 reservation stays disabled.
2. Reserve .30, open the four-change dialog and check its address and MAC.
   All four 900×285 dialog captures had the same SHA-256:
   76ff5b5f67124a7a5754e925e0a200c0131301064be57fcb7e94672dc1cb3e11.
   Escape, reopen, close, reserve 2001:db8::20 and inspect both hosts and
   hostid in the nine changes. No /etc/config/dhcp change. Revert 200,
   no indicator, file still byte-identical.
3. Reserve only .30. Checked: apply_rollback 200 → confirm 200; unchecked:
   select the actual dropdown item, apply_unchecked 204 → confirm 204.
   The initial invisible dropdown failed this test. After reload, read
   `uci show dhcp` independently: .30 present, labv6 absent, .30 disabled.

## Not proved / acceptance boundary

No complete LuCI replacement: other views remain unavailable. Conditional
upgrades, DSL and Wi-Fi were hidden here and are not implemented. The lab
had one software default IPv4 route and synthetic port labels, no physical
carrier. No claim for live multi-WAN, switch counters, PoE, real client
renewal, radio data, interruption recovery, all languages or legacy browsers.
A network-setting warning remains conservative rather than peer-specific.

Before enabling anything on a separately authorized, recoverable AX3000T,
compare original and staged endpoint on the same isolated LAN, same snapshot
and two test clients. Record link changes vs `ubus call network.device status`,
route and DNS vs `ubus call network.interface dump`, v4/v6 lease and new
lease after renewal vs a read-only DHCP lease query. Check a second session,
revert, apply, reload and loss of contact during rollback; distinguish saved
file, daemon reload and actual assigned address. Require no unrelated edits,
no duplicate reservation or missing rollback, bounded RAM and usable repeated
loads under the same work. Stop on divergence; restore the original endpoint,
snapshot and clients and verify original readback before another trial.
