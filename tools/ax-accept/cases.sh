#!/bin/sh
set -eu
case "$1" in --sim) guard=./sim;; --approved) guard=./watch;; *) exit 2;; esac
run_case(){
  expect=$1; shift
  echo case "$@"
  date -u +%FT%TZ
  rc=0
  "$guard" "$@" </dev/null 2>err || rc=$?
  cat err
  test "$rc" = "$expect" || exit 1
}
case "$2" in
 empty|pad) run_case 0 empty;;
 uhttpd) mkdir -p root/www; echo ok >root/www/a; chmod 755 root/www; chmod 644 root/www/a; run_case 0 http;;
 combo) run_case 0 combo;;
 uci) run_case 0 /uci -q get ax.sample.value; run_case 1 /uci -q get ax.sample.absent;;
 validate_data) run_case 0 /validate_data port 80; run_case 1 /validate_data port 65536;;
 fwtool)
 printf 'fixture' > root/img; printf '{"meta":42}\n' >root/meta
 run_case 0 /fwtool -I /meta /img
 sha256sum root/img
 run_case 0 /fwtool -i /out /img
 cmp root/meta root/out
 head -c 15 root/img >root/short
 run_case 1 /fwtool -q -i /bad /short
 run_case 0 /fwtool -t -i /again /img
 cmp root/meta root/again; test "$(cat root/img)" = fixture;;
 *) exit 2;;
esac
