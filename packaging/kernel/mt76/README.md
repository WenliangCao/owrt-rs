# mt7915 WED RED token watermark patch (OpenWrt 25.12.6 / mt76 r3)

`patches/900-wifi-mt76-mt7915-tunable-wed-red-watermark.patch` targets the exact
OpenWrt `v25.12.6` mt76 package revision: upstream `openwrt/mt76` commit
`39c960c3ada558b4c2e7915772483d3731573d09` plus the OpenWrt package patches in
`package/kernel/mt76/patches`.

The stock mt7915 WED RED global token watermark is high 3840 / low 2304. At about
500 Mbps Wi-Fi, that range represents roughly 55–92 ms of MPDU backlog. The patch
keeps those values as defaults but adds controlled tuning.

## Build integration

Copy the patch into an OpenWrt 25.12.6 SDK or buildroot at:

```text
package/kernel/mt76/patches/900-wifi-mt76-mt7915-tunable-wed-red-watermark.patch
```

Then rebuild the wireless kernel package, for example:

```sh
make package/kernel/mt76/clean
make package/kernel/mt76/compile V=s
```

The resulting `kmod-mt7915e` accepts optional module parameters:

```text
wed_red_high_mark=<128..3840>
wed_red_low_mark=<64..high-1>
```

Zero means the stock driver defaults. Invalid combinations warn and fall back to
3840/2304.

## Runtime tuning and rollback

When WED is active, the primary phy exposes:

```text
/sys/kernel/debug/ieee80211/phy0/mt76/wed_red_watermark
```

Read status:

```sh
cat /sys/kernel/debug/ieee80211/phy0/mt76/wed_red_watermark
```

Set a lower watermark pair:

```sh
echo '1024 512' > /sys/kernel/debug/ieee80211/phy0/mt76/wed_red_watermark
```

Rollback immediately:

```sh
echo default > /sys/kernel/debug/ieee80211/phy0/mt76/wed_red_watermark
# or exact stock regardless of module parameters:
echo stock > /sys/kernel/debug/ieee80211/phy0/mt76/wed_red_watermark
```

The value programmed successfully through debugfs is retained across SER resets.
Writing `default` restores the module-parameter defaults (stock 3840/2304 when no module override is supplied). Writing `stock` always restores literal stock 3840/2304. Runtime writes perform a RED disable → watermark update → enable reload so WA firmware applies the value immediately.

## Stage 2 observational verification

After each live watermark change, verify token occupancy/drop behavior in WED
`txinfo` and station queueing in `hw-queues`; a latency claim is valid only if
the WA token-pool backlog actually falls. Build the reproducible SDK artifact
with `tools/build_mt76_wed_kmod.sh` (it applies every patch in `patches/`, not
only this one, and lists them in its manifest), then compare `.ko` SHA256, `vermagic`, and
`depends` with the pinned stock OpenWrt 25.12.6 `kmod-mt7915e` before staging.

Before any device trial, compare the candidate against the router's actual
installed module as well:

```sh
modinfo /lib/modules/$(uname -r)/mt7915e.ko
```

Both `vermagic` and `depends` must match exactly. Stage the candidate only in
tmpfs as `/tmp/owrt-mt7915-trial-$TOKEN/mt7915e.ko`, with a standard
`sha256sum` manifest beside it:

```sh
mkdir -p "/tmp/owrt-mt7915-trial-$TOKEN"
cp mt7915e.ko "/tmp/owrt-mt7915-trial-$TOKEN/mt7915e.ko"
(cd "/tmp/owrt-mt7915-trial-$TOKEN" && sha256sum mt7915e.ko > mt7915e.sha256)
```

Then use:

```sh
tools/mt7915_kmod_trial_guard.sh check "$TOKEN" "$(cat /proc/sys/kernel/random/boot_id)"
tools/mt7915_kmod_trial_guard.sh arm "$TOKEN" "$(cat /proc/sys/kernel/random/boot_id)" 180
```

The guard is zero-overlay: it never writes the root overlay, loads the candidate
with `insmod` from `/tmp`, and runs a detached rollback timer independent of the
Wi-Fi/SSH session. Timeout or explicit rollback is `wifi down` → `rmmod` →
stock `modprobe mt7915e` from the untouched ROM/overlay → `wifi up`; failure of
that restore path forces `/sbin/reboot -f`, which also returns to stock because
the overlay was never modified. Confirmation is explicit:

```sh
tools/mt7915_kmod_trial_guard.sh confirm "$TOKEN" "$(cat /proc/sys/kernel/random/boot_id)"
```

The first trial must establish whether `rmmod mt7915e` can detach while WED is
active after `wifi down`. If it cannot, the guard aborts without touching the
overlay; use a separately authorized one-shot reboot-fused trial design rather
than treating live reload as available.

`apk add --force-reinstall kmod-mt7915e` is only the post-adoption package
rollback after a winning configuration has deliberately been persisted. It is
not the Stage 2 RAM-only trial rollback mechanism.

## Verification

`tools/check_mt76_wed_patch.sh` performs an offline format check by default. With
an exact mt76 checkout and the OpenWrt patch directory it copies the checkout,
applies every upstream package patch, then verifies this patch with zero-fuzz
`git apply --check`.
