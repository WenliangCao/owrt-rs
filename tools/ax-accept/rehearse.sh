#!/bin/sh
set -eu
mkdir -p root/lib
for f in libc.so libgcc_s.so.1 libubox.so.20260213 libuci.so.20250120 libvalidate.so; do : > "root/lib/$f"; done
"${CC:-gcc}" -Wall -Wextra -Werror -Os -s -static watch.c -o watch
"${CC:-gcc}" -Wall -Wextra -Werror -Os -s -static -DREHEARSE watch.c -o sim
test "$(./watch --limits)" = "65536 71680"
sudo -n env AX_HOME="$HOME" INJECT=warn ./sim empty >warn.log
test "$(grep -c '^warning memory$' warn.log)" = 1
for mode in missing nomem hot low drop death timeout; do
  rc=0
  sudo -n env AX_HOME="$HOME" INJECT="$mode" ./sim stall > "$mode.log" || rc=$?
  echo "$mode $rc $(tail -1 "$mode.log")"
  if [ "$mode" = death ]; then test "$rc" = 123; else test "$rc" = 124; fi
  case "$mode" in
    low) grep -qx 'stop reserve' "$mode.log";;
    missing|nomem) grep -qx 'stop missing' "$mode.log";;
    hot|drop) grep -qx "stop $mode" "$mode.log";;
  esac
  ! pgrep -fx './sim stall' >/dev/null || exit 1
done
sudo -n env AX_HOME="$HOME" INJECT=normal ./sim empty
sha256sum watch sim
"${CC:-gcc}" -Wall -Wextra -Werror -Os -s -static combo.c -o combo
sha256sum combo
if [ -d candidate ]; then
 for pair in uhttpd-O uhttpd-V uhttpd-N combo-O combo-V combo-H combo-N; do
  dir=$(mktemp -d "trial-$pair.XXXXXX")
  cp sim lab.sh cases.sh combo "$dir/"
  case "$pair" in
   uhttpd-N) cp candidate/uhttpd "$dir/input";;
   combo-H) cp candidate/uhttpd "$dir/";;
   combo-N) cp candidate/ubusd candidate/rpcd candidate/uhttpd "$dir/";;
  esac
  chmod 700 "$dir"/*
  echo "$dir"
  (cd "$dir" && sh lab.sh --sim "${pair%-*}" "${pair#*-}") >"$dir/out" 2>&1
  grep -E '^(exit|static|cancel|version|features)' "$dir/out"
 done
fi
