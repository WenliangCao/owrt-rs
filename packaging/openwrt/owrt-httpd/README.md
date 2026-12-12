# OpenWrt package: owrt-httpd

> **Build intermediate.** The released image does not install this package or its
> switch: `owrt-control-plane` places the program at its standard path (see
> [docs/RELEASE.md](../../../docs/RELEASE.md)). The switch, `boot-enable` and bind
> mounts below belong to the retired layered deployment (decision 0022).

Packages `components/httpd` (with `components/ubus`) for the pinned OpenWrt
25.12.5 `mediatek/filogic` SDK as `/usr/sbin/httpd-rs`. The binary accepts
uhttpd's command line; `/etc/init.d/owrt-httpd` builds it from
`/etc/config/uhttpd` exactly like the stock init script. `--call-log FILE`
(the `/ubus` object/method inventory used by stage 5) is a debug facility --
it rewrites its file under a lock on every `/ubus` request -- and is not
passed in production; `tools/r14_go_live_device.sh` adds it for side-by-side
probing.

Installation is inert. `owrt-httpd-switch enable` stops the stock `uhttpd`
service, starts `httpd-rs` on the same ports and fails closed (restarts uhttpd)
if nothing answers on the HTTP port within 20 s. `disable` swaps back.
`boot-enable on|off` swaps the rc.d links of `uhttpd` and `owrt-httpd`.

TLS uses rustls with the ring provider and the existing DER certificate/key
(`/etc/uhttpd.crt`, `/etc/uhttpd.key`); see decision 0009.
