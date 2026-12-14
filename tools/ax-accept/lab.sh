#!/bin/sh
set -eu
umask 077
case "$1" in --sim) base=$HOME/owrt-cdiff/rootfs; live=$HOME/owrt-cdiff/shipped; dir=$PWD;;
 --approved) base=/usr/libexec/owrt-stock; live=; dir=$PWD;; *) exit 2;; esac
mkdir -p root/lib root/etc/config root/tmp/.uci
printf "config test 'sample'\n option value 'ready'\n" > root/etc/config/ax
for f in libc.so libgcc_s.so.1 libubox.so.20260213 libuci.so.20250120 libvalidate.so libjson_script.so.20260213 libblobmsg_json.so.20260213 libubus.so.20251202; do : > "root/lib/$f"; done
mkdir -p root/usr/lib
: > root/usr/lib/libjson-c.so.5
ln -sf libc.so root/lib/ld-musl-aarch64.so.1
case "$2-$3" in
 uhttpd-O) cp "$base/usr/sbin/uhttpd" root/uhttpd;;
 uhttpd-V) cp "$live/usr/sbin/uhttpd" root/uhttpd;;
 uhttpd-N) ln -f "$dir/input" root/uhttpd;;
 combo-O) cp "$base/sbin/ubusd" root/ubusd; cp "$base/sbin/rpcd" root/rpcd; cp "$base/usr/sbin/uhttpd" root/uhttpd; ln -f "$dir/combo" root/combo;;
 combo-H) cp "$live/sbin/ubusd" root/ubusd; cp "$live/sbin/rpcd" root/rpcd; ln -f "$dir/uhttpd" root/uhttpd; ln -f "$dir/combo" root/combo;;
 combo-V) cp "$live/sbin/ubusd" root/ubusd; cp "$live/sbin/rpcd" root/rpcd; cp "$live/usr/sbin/uhttpd" root/uhttpd; ln -f "$dir/combo" root/combo;;
 combo-N) ln -f "$dir/ubusd" root/ubusd; ln -f "$dir/rpcd" root/rpcd; ln -f "$dir/uhttpd" root/uhttpd; ln -f "$dir/combo" root/combo;;
 uci-O) cp "$base/sbin/uci" root/uci;; uci-V) cp "$live/sbin/uci" root/uci;;
 validate_data-V) cp "$live/sbin/validate_data" root/validate_data;; fwtool-V) cp "$live/usr/bin/fwtool" root/fwtool;;
 uci-N|validate_data-N|fwtool-N) ln -f "$dir/input" "root/$2";;
 empty-E|pad-E) ;;
 *) exit 2;; esac
if [ "$2" = combo ]; then
 mkdir -p root/dev; : >root/dev/urandom
 printf "%s\n" "root:x:0:0:root:/root:/bin/false" >root/etc/passwd
 printf "%s\n" "root:x:0:" >root/etc/group
 mkdir -p root/usr/lib/rpcd root/usr/lib/ucode/luci root/usr/share/rpcd/ucode root/usr/share/ucode/luci root/var/run/ubus
 for f in lib/libnl-tiny.so.1 lib/uhttpd_ubus.so lib/rpcd/ucode.so lib/libucode.so.20230711 \
          lib/ucode/fs.so lib/ucode/uci.so lib/ucode/ubus.so lib/ucode/luci/core.so \
          share/rpcd/ucode/luci share/ucode/luci/sys.uc share/ucode/luci/version.uc share/ucode/luci/zoneinfo.uc; do
  : > "root/usr/$f"
 done
 sha256sum root/ubusd root/rpcd root/uhttpd
 if [ "$1" = --approved ]; then
  test "$(sha256sum root/ubusd | cut -d' ' -f1)" = "$5"
  test "$(sha256sum root/rpcd | cut -d' ' -f1)" = "$6"
  test "$(sha256sum root/uhttpd | cut -d' ' -f1)" = "$7"
 fi
fi
if [ "$2" != empty ] && [ "$2" != pad ]; then
 chmod 700 "root/$2"
 sha256sum "root/$2"
 if [ "$1" = --approved ]; then test "$(sha256sum "root/$2"|cut -d' ' -f1)" = "$4"; fi
fi
if [ "$1" = --sim ]; then
 sudo -n env AX_HOME="$HOME" INJECT=normal sh cases.sh "$1" "$2"
else
 sh cases.sh "$1" "$2"
fi
