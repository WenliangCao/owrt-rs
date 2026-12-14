#!/bin/sh
set -eu
umask 077
case "$1" in --sim) base=$HOME/owrt-cdiff/rootfs; live=$HOME/owrt-cdiff/shipped; dir=$HOME/accept1214/b01;;
 --approved) base=/usr/libexec/owrt-stock; live=; dir=$PWD;; *) exit 2;; esac
mkdir -p root/lib root/etc/config root/tmp/.uci
printf "config test 'sample'\n option value 'ready'\n" > root/etc/config/ax
for f in libc.so libgcc_s.so.1 libubox.so.20260213 libuci.so.20250120 libvalidate.so; do : > "root/lib/$f"; done
ln -sf libc.so root/lib/ld-musl-aarch64.so.1
case "$2-$3" in
 uci-O) cp "$base/sbin/uci" root/uci;; uci-V) cp "$live/sbin/uci" root/uci;;
 validate_data-O) cp "$live/sbin/validate_data" root/validate_data;; fwtool-O) cp "$live/usr/bin/fwtool" root/fwtool;;
 uci-N|validate_data-N|fwtool-N) ln -f "$dir/input" "root/$2";;
 empty-E|pad-E) sh cases.sh "$1" "$2";exit;; *) exit 2;; esac
chmod 700 "root/$2"
sha256sum "root/$2"
if [ "$1" = --sim ]; then sudo env AX_HOME="$HOME" sh cases.sh "$1" "$2"; else
 test "$(sha256sum "root/$2"|cut -d' ' -f1)" = "$4"
 sh cases.sh "$1" "$2"
fi
