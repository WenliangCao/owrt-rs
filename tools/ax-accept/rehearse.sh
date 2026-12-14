#!/bin/sh
set -eu
mkdir -p root/lib
for f in libc.so libgcc_s.so.1 libubox.so.20260213 libuci.so.20250120 libvalidate.so; do : > "root/lib/$f"; done
gcc -Wall -Wextra -Werror -Os -s -static watch.c -o watch
gcc -Wall -Wextra -Werror -Os -s -static -DREHEARSE watch.c -o sim
for mode in missing hot low death timeout; do
  rc=0
  sudo env AX_HOME="$HOME" INJECT="$mode" ./sim stall > "$mode.log" || rc=$?
  echo "$mode $rc $(tail -1 "$mode.log")"
  if [ "$mode" = death ]; then test "$rc" = 123; else test "$rc" = 124; fi
  ! pgrep -fx './sim stall' >/dev/null || exit 1
done
sudo env AX_HOME="$HOME" ./sim empty
sha256sum watch sim
