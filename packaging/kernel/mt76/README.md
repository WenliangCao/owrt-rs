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
with `tools/build_mt76_wed_kmod.sh`, then compare `.ko` SHA256 and `vermagic`
with the pinned stock OpenWrt 25.12.6 `kmod-mt7915e` before installation.
Rollback is the stock package:

```sh
apk add --force-reinstall kmod-mt7915e
```

## Verification

`tools/check_mt76_wed_patch.sh` performs an offline format check by default. With
an exact mt76 checkout and the OpenWrt patch directory it copies the checkout,
applies every upstream package patch, then verifies this patch with zero-fuzz
`git apply --check`.
