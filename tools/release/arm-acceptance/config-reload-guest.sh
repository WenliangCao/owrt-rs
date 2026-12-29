#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Test-only S99 guest observer. This script is never added to a firmware or
# run against a real system. Matched-boot supplies the guard only in QEMU's
# ephemeral cpio. Do not select or change any network interface.
set -eu
[ -f /qa-disposable-config-guest ] && [ -d /proc/1 ] && [ "$$" != 1 ]
case "$(cat /proc/cmdline)" in *'rdinit=/sbin/init'*) ;; *) exit 2;; esac
get() { /sbin/uci -q get 'system.@system[0].hostname'; }
set_host() { /sbin/uci set "system.@system[0].hostname=$1" && /sbin/uci commit system; }
wait_live() {
    want=$1; limit=$2; i=0
    while [ "$i" -lt "$limit" ]; do
        [ "$(cat /proc/sys/kernel/hostname)" != "$want" ] || return 0
        sleep 1; i=$((i+1))
    done
    [ "$(cat /proc/sys/kernel/hostname)" = "$want" ]
}
before=$(get); [ -n "$before" ]
target=owrt-qa-next; [ "$before" != "$target" ]
initial=0; [ "$(cat /proc/sys/kernel/hostname)" != "$before" ] || initial=1
# Baseline first, because the documented normal reload records packages'
# prior rendered state. This is a regular UCI/ubus path, not injected events.
if /sbin/reload_config; then baseline=0; else baseline=$?; fi
set_host "$target"
[ "$(get)" = "$target" ]
grep -Fq "$target" /etc/config/system
if /sbin/reload_config; then notify=0; else notify=$?; fi
auto=0; if wait_live "$target" 8; then auto=1; fi
retry=na; manual=na
if [ "$auto" = 0 ]; then
    set_host "$target"
    if /sbin/reload_config && wait_live "$target" 4; then retry=1; else retry=0; fi
    if [ "$retry" = 0 ]; then
        if /etc/init.d/system reload && wait_live "$target" 4; then manual=1; else manual=0; fi
    fi
fi
# Return to the value found in this particular fresh RAM guest. Check both
# persistence and live state; never call reboot, flash, or configure WAN.
set_host "$before"
restored=0
if /etc/init.d/system reload && wait_live "$before" 4 && [ "$(get)" = "$before" ]; then restored=1; fi
printf '<3>OWRT-QUAL-CONFIG initial=%s baseline_rc=%s notify_rc=%s auto=%s same_value=%s explicit=%s restored=%s\n' \
    "$initial" "$baseline" "$notify" "$auto" "$retry" "$manual" "$restored" >/dev/kmsg
