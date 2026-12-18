#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-only
# Operator-only snapshot, without printing a MAC, address, cookie or SSID.
# 'light' avoids the destructive MIB port. Reading bind is explicitly opt-in.
set -eu
case ${1:-} in
    light|bind) mode=$1; shift ;;
    *) echo "usage: observe.sh light|bind [interface ...]" >&2; exit 2 ;;
esac
export LC_ALL=C
printf 'mode=%s kernel=%s uptime=' "$mode" "$(uname -r)"
cut -d' ' -f1 /proc/uptime
awk '/^(MemAvailable|SUnreclaim|Slab|VmallocUsed|CmaFree):/ {print $1, $2, $3}' /proc/meminfo
awk '/^cpu |^ctxt |^intr / { if ($1 == "intr") print $1,$2; else print }' /proc/stat
awk '/NET_RX:|NET_TX:/{print}' /proc/softirqs
if [ -r /proc/net/nf_conntrack ]; then
    awk '{n++; if (/\[HW_OFFLOAD\]/) hw++; if (/\[OFFLOAD\]/) sw++}
         END {print "conntrack",n+0,"HW_OFFLOAD",hw+0,"OFFLOAD",sw+0}' /proc/net/nf_conntrack
else
    echo 'conntrack unavailable'
fi
for interface do
    case $interface in ''|.|..|*[![:alnum:]_.:-]*) echo "invalid interface" >&2; exit 2 ;; esac
    for field in rx_bytes tx_bytes rx_packets tx_packets rx_dropped tx_dropped rx_errors tx_errors; do
        file=/sys/class/net/$interface/statistics/$field
        if [ -r "$file" ]; then
            printf '%s %s ' "$interface" "$field"
            cat "$file"
        else
            printf '%s %s unavailable\n' "$interface" "$field"
        fi
    done
done
if [ "$mode" = bind ]; then
    for p in ppe0 ppe1; do
        file=/sys/kernel/debug/$p/bind
        if [ ! -r "$file" ]; then echo "$p unavailable"; continue; fi
        awk -v p="$p" '
            $2 != "BND" || $(NF-1) !~ /^packets=[0-9]+$/ || $NF !~ /^bytes=[0-9]+$/ {bad++; next}
            {
                n++; if ($3=="IPv4") v4++; if ($3=="IPv6") v6++
                packets += substr($(NF-1),9); bytes += substr($NF,7)
            }
            END {
                printf "%s bound=%u v4=%u v6=%u packets=%.0f bytes=%.0f malformed=%u\n",p,n,v4,v6,packets,bytes,bad
                if (bad) exit 1
            }' "$file"
    done
fi
