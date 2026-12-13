#!/bin/sh
# One endpoint; stdout is private. No writes, remote execution, or polling.
set -efu
case "${1-}:$#" in
    --fixture:2)
        root=$2
        [ -n "$root" ] && [ -f "$root/fixture-only" ] || exit 2 ;;
    --approved-local:1)
        # Authorization is out-of-band; this guard only prevents mistakes.
        [ "${AX3000T_OBSERVE:-}" = approved ] || exit 2
        root= ;;
    *) echo 'expected --fixture DIR or a separately approved local observation' >&2; exit 2 ;;
esac
proc="$root/proc"
stamp() {
    read -r up rest < "$proc/uptime"
    printf '%s %s\n' "$1" "$up"
}
scalar() {
    if [ -r "$2" ] && read -r number rest < "$2"; then
        printf '%s %s\n' "$1" "$number"
    fi
}
stamp begin
read -r boot < "$proc/sys/kernel/random/boot_id"
printf 'boot %s\n' "$boot"
while read -r key value tail; do
    case "$key" in
        cpu|cpu0|cpu1) printf '%s %s %s\n' "$key" "$value" "$tail" ;;
        ctxt|processes|intr|softirq) printf '%s %s\n' "$key" "$value" ;;
    esac
done < "$proc/stat"
while read -r key value unit; do
    case "$key" in
        MemTotal:|MemAvailable:|Slab:|SUnreclaim:|KernelStack:|PageTables:|Cached:|Shmem:|Dirty:|Writeback:|VmallocUsed:)
            printf '%s %s\n' "${key%:}" "$value" ;;
    esac
done < "$proc/meminfo"
for k in count max; do scalar "ct_$k" "$proc/sys/net/netfilter/nf_conntrack_$k"; done
scalar temp_mC "$root/sys/class/thermal/thermal_zone0/temp"
for dev in wan eth0; do
    for k in rx_bytes tx_bytes rx_packets tx_packets rx_dropped tx_dropped; do
        scalar "${dev}_$k" "$root/sys/class/net/$dev/statistics/$k"
    done
done
# stat fields after the final ') ': starttime=20, minflt=8, utime=12, stime=13.
# Skip races instead of joining different incarnations of one PID.
set +f
for dir in "$proc"/[0-9]*; do
    set -f
    [ -r "$dir/stat" ] && read -r line < "$dir/stat" || continue
    pid=${dir##*/}
    name=${line#*(}
    name=${name%)*}
    case "$name" in
        hostapd|wpa_supplicant|netifd|dnsmasq|odhcpd|odhcp6c|udhcpc|pppd|ubusd|logd|procd|rpcd|uhttpd|ujail|ubus|uci|nft|fw4|ucode|jshn|crond) ;;
        netmon.sh) name=netmon ;;
        napi/phy*) name=napi-wifi ;;
        napi/mtk_eth*) name=napi-eth ;;
        mt76-tx*) name=mt76-tx ;;
        ksoftirqd*) name=ksoftirqd ;;
        kworker/*) name=kworker ;;
        *) name=other ;;
    esac
    set -- ${line##*) }
    [ "$#" -ge 22 ] || continue
    start=${20}
    counters="$8 ${12} ${13} ${14} ${15} ${22}"
    hwm=-; anon=-; pss=-
    if [ -r "$dir/status" ]; then
        while read -r k v rest; do
            case "$k" in VmHWM:) hwm=$v ;; RssAnon:) anon=$v ;; esac
        done < "$dir/status" || continue
    fi
    if [ "${DETAIL:-0}" = 1 ] && [ -r "$dir/smaps_rollup" ]; then
        while read -r k v rest; do
            case "$k" in Pss:) pss=$v; break ;; esac
        done < "$dir/smaps_rollup" || continue
    fi
    read -r check < "$dir/stat" || continue
    set -- ${check##*) }
    [ "$#" -ge 22 ] && [ "${20}" = "$start" ] || continue
    printf 'p %s %s %s %s %s %s %s\n' "$pid" "$start" "$name" "$counters" "$hwm" "$anon" "$pss"
done
stamp end
