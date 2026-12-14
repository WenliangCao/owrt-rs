#!/bin/sh
set -eu
[ "$$" = 2 ] && [ -p /proc/kmsg ] && [ "$(ls /sys/class/net)" = lo ] || exit 125
umask 022
cd /tmp/test
b=./Oubusd; r=./Orpcd; h=./Ouhttpd
case "$1" in
 O) ;; V) b=/sbin/ubusd; r=/sbin/rpcd; h=/usr/sbin/uhttpd;;
 H) h=./httpd-rs;; B) b=./ubusd-rs;; R) r=./rpcd-rs;;
 D) h=./httpd-rs; b=./ubusd-rs;;
 N|S) h=./httpd-rs; b=./ubusd-rs; r=./rpcd-rs; [ "$1" != S ] || h=./suite;;
 *) exit 2;;
esac
touch /etc/config/rpcd
"$b" & bus=$!
sleep 1
"$r" & rpc=$!
"$h" -f -h /www -p 127.0.0.1:8080 -u /ubus & web=$!
sleep 1
for p in $web $bus $rpc; do sha256sum /proc/$p/exe; done
ubus call luci getVersion
measure() {
 for p in $web $bus $rpc; do
  awk '{print "ticks",$14+$15+$16+$17,$22}' /proc/$p/stat
  awk '/^(RssAnon|VmHWM):/{print $1,$2}' /proc/$p/status
 done
}
measure
./request
measure
