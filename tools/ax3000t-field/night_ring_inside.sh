#!/bin/sh
# Invoked as PID 2 in night_lab.sh's meter sandbox, on Oracle only.
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[ "$1" = meter ] && [ "$$" = 2 ] && [ "$OWRT_BENCH_NAMESPACE" = 1 ] || exit 125
[ "$(ls /sys/class/net)" = lo ] && [ -p /proc/kmsg ] && [ ! -e /dev/watchdog ] || exit 125
[ ! -e /dev/log ] && [ ! -e /var/run/ubus/ubus.sock ] && [ -z "$(ls -A /etc/config)" ] || exit 125
case "$RING_KB" in 16|2048) ;; *) exit 125;; esac
case "$2" in V) service=/sbin/logd;; M) service=/tmp/test/logd-rs;; *) exit 125;; esac
/sbin/ubusd & bus=$!
sleep 1
"$service" -S "$RING_KB" & worker=$!
sleep 1
ubus list log | grep -qx log
sha256sum /proc/$bus/exe /proc/$worker/exe /sbin/logread
/tmp/test/probe "$worker" "$RING_KB" "$RING_CASE"
kill "$worker"
wait "$worker" || [ "$?" = 143 ]
[ ! -e /proc/$worker ]
kill "$bus"
wait "$bus" || [ "$?" = 143 ]
echo stopped
