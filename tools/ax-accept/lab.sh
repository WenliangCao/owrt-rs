#!/bin/sh
set -eu
umask 077
case "$1" in --sim) base=$HOME/owrt-cdiff/rootfs; live=$HOME/owrt-cdiff/shipped; dir=$HOME/accept1214/b01;;
 --approved) base=/usr/libexec/owrt-stock; live=; dir=$PWD;; *) exit 2;; esac
mkdir -p root/lib root/etc/config root/tmp/.uci
printf "config test 'sample'\n option value 'ready'\n" > root/etc/config/ax
for f in libc.so libgcc_s.so.1 libubox.so.20260213 libuci.so.20250120 libvalidate.so libjson_script.so.20260213 libblobmsg_json.so.20260213 libjson-c.so.5 libubus.so.20251202 libnl-tiny.so.1; do : > "root/lib/$f"; done
ln -sf libc.so root/lib/ld-musl-aarch64.so.1
case "$2-$3" in
 uhttpd-O) cp "$base/usr/sbin/uhttpd" root/uhttpd;;
 uhttpd-V) cp "$live/usr/sbin/uhttpd" root/uhttpd;;
 uhttpd-N) ln -f "$dir/input" root/uhttpd;;
 combo-O) cp "$base/sbin/ubusd" root/ubusd; cp "$base/sbin/rpcd" root/rpcd; cp "$base/usr/sbin/uhttpd" root/uhttpd; ln -f "$dir/combo" root/combo;;
 combo-H) cp /sbin/ubusd root/ubusd; cp /sbin/rpcd root/rpcd; ln -f "$dir/uhttpd" root/uhttpd; ln -f "$dir/combo" root/combo;;
 combo-V) cp /sbin/ubusd root/ubusd; cp /sbin/rpcd root/rpcd; cp /usr/sbin/uhttpd root/uhttpd; ln -f "$dir/combo" root/combo;;
 combo-N) ln -f "$dir/ubusd" root/ubusd; ln -f "$dir/rpcd" root/rpcd; ln -f "$dir/uhttpd" root/uhttpd; ln -f "$dir/combo" root/combo;;
 uci-O) cp "$base/sbin/uci" root/uci;; uci-V) cp "$live/sbin/uci" root/uci;;
 validate_data-V) cp /sbin/validate_data root/validate_data;; fwtool-V) cp /usr/bin/fwtool root/fwtool;;
 uci-N|validate_data-N|fwtool-N) ln -f "$dir/input" "root/$2";;
 empty-E|pad-E) sh cases.sh "$1" "$2";exit;; *) exit 2;; esac
if [ "$2" = combo ]; then
 mkdir -p root/usr/lib/rpcd root/usr/share/rpcd/acl.d root/var/run/ubus
 cp /usr/lib/rpcd/luci.so root/usr/lib/rpcd/luci.so
 cp /lib/libubus.so.20251202 root/lib/libubus.so.20251202
 cp /usr/lib/libnl-tiny.so.1 root/lib/libnl-tiny.so.1
fi
chmod 700 "root/$2"
sha256sum "root/$2"
if [ "$1" = --sim ]; then sudo env AX_HOME="$HOME" sh cases.sh "$1" "$2"; else
 test "$(sha256sum "root/$2"|cut -d' ' -f1)" = "$4"
 sh cases.sh "$1" "$2"
fi
