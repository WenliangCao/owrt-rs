#!/bin/sh
# On-device paired windows for wan6 RA hold-off (H) and the 911 beacon filter (W).
# RAM only: staged UCI plus a module parameter; nothing is committed to flash.
# Usage: AX3000T_MODIFY=approved sh cells.sh OUTDIR CAPTURE [CELLS] [SECONDS]
#   CELLS defaults to "V V H H V V"; W needs a loaded mt7915e with obss_bcn_duty_ms.
# Run it detached (setsid): changing a cell restarts wan6 and drops IPv6 for seconds.
set -u
[ "${AX3000T_MODIFY:-}" = approved ] || { echo 'modifying run not approved' >&2; exit 2; }
out=${1:?output directory} capture=${2:?capture.sh} cells=${3:-V V H H V V} seconds=${4:-180}
duty=/sys/module/mt7915e/parameters/obss_bcn_duty_ms
[ -z "$(uci changes)" ] || { echo 'staged UCI changes present' >&2; exit 2; }
[ -z "$(uci -q get network.wan6.ra_holdoff)" ] || { echo 'ra_holdoff already configured' >&2; exit 2; }
case "$cells" in *W*) [ -w "$duty" ] || { echo 'loaded mt7915e has no beacon filter' >&2; exit 2; } ;; esac
case "$out" in /tmp/*) ;; *) echo 'OUTDIR must be under /tmp' >&2; exit 2 ;; esac
mkdir "$out" || exit 2
was=; [ -r "$duty" ] && was=$(cat "$duty")
restore() {
    trap - EXIT
    uci -q revert network
    ubus call network reload
    [ -z "$was" ] || echo "$was" > "$duty"
}
trap restore EXIT
trap 'exit 1' HUP INT TERM
endpoint() { AX3000T_OBSERVE=approved sh "$capture" --approved-local > "$out/$1.txt"; }
n=0
for cell in $cells; do
    n=$((n+1))
    [ ! -w "$duty" ] || case "$cell" in *W*) echo 10000 > "$duty" ;; *) echo 0 > "$duty" ;; esac
    case "$cell" in H*) uci set network.wan6.ra_holdoff=60 ;; *) uci -q revert network ;; esac
    ubus call network reload
    sleep 25
    # Record what is running, not what was asked for.
    running=3; tr '\0' '\n' < "/proc/$(pidof odhcp6c)/cmdline" | grep -qx -- -m60 && running=60
    echo "$n-$cell holdoff=$running duty=$(cat "$duty" 2>/dev/null || echo absent)" >> "$out/log"
    endpoint "$n-$cell-a"; sleep "$seconds"; endpoint "$n-$cell-b"
done
echo complete >> "$out/log"
