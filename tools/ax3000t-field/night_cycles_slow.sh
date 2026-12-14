#!/bin/sh
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[ "$$" = 2 ] && [ "$(ls /sys/class/net)" = lo ] && [ -p /proc/kmsg ] || exit 125
[ ! -e /dev/watchdog ] && [ ! -e /dev/log ] && [ ! -e /var/run/ubus/ubus.sock ] || exit 125
[ -z "$(ls -A /etc/config)" ] && [ "$1" = bus ] || exit 125
case "$2" in V) bus=/sbin/ubusd;; M) bus=/tmp/test/ubusd-rs;; *) exit 2;; esac
"$bus" & b=$!
sleep 1
sha256sum /proc/$b/exe
for mode in fast paused; do
    echo mode "$mode"
    echo baseline "$(ls /proc/$b/fd | wc -l)"
    ubus -S listen cycles >/tmp/stream & listener=$!
    sleep 1
    if [ "$mode" = paused ]; then kill -STOP "$listener"; fi
    body=$(awk 'BEGIN{for(i=0;i<8192;i++)printf "a"}')
    seq=0
    while [ "$seq" -lt 64 ]; do
        seq=$((seq+1))
        ubus -t 2 send cycles "{\"seq\":$seq,\"fill\":\"$body\"}"
        if [ $((seq % 8)) = 0 ]; then
            ubus -t 2 list >/dev/null
            echo active "$seq" "$(wc -c </tmp/stream)"
        fi
    done
    if [ "$mode" = paused ]; then kill -CONT "$listener"; fi
    sleep 2
    kill "$listener"; wait "$listener" || :
    sleep 1
    echo restored "$(ls /proc/$b/fd | wc -l)" "$(wc -c </tmp/stream)"
    awk -F'"seq":' 'NF>1{print "seen",$2+0,length($0)}' /tmp/stream
done
