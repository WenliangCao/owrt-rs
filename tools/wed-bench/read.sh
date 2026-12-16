#!/bin/sh
# Read-only OpenWrt 25.12.6 observer. Run over one SSH connection.
set -eu
peer=$1
wed=/sys/kernel/debug/wed0

metadata() {
    table=$(nft -s list flowtable inet fw4 ft)
    printf '%s\n' "$table" | awk '
        /flowtable ft/ {found=1}
        /^[[:space:]]*flags[[:space:]]+offload;?[[:space:]]*$/ {hw=1}
        END {if (!found) exit 1; print "hfo", hw+0}'
    enabled=$(cat /sys/module/mt7915e/parameters/wed_enable)
    release=$(uname -r)
    taint=$(cat /proc/sys/kernel/tainted)
    boot=$(sha256sum /proc/sys/kernel/random/boot_id)
    echo "wed $enabled"
    echo "kernel $release"
    echo "taint $taint"
    echo "boot ${boot%% *}"
    modules=/lib/modules/$release
    dt=/sys/firmware/devicetree/base
    set -- "$dt/model" "$dt/chosen/bootargs-append" "$dt"/soc/*/mdio-bus/switch@1f/status
    for component in /sys/kernel/notes "$modules/mt76.ko" "$modules/mt76-connac-lib.ko" "$modules/mt7915e.ko" \
        /lib/firmware/mediatek/mt7981_wo.bin /lib/firmware/mediatek/mt7981_wa.bin \
        /lib/firmware/mediatek/mt7981_wm.bin /lib/firmware/mediatek/mt7981_rom_patch.bin "$@"; do
        if [ -r "$component" ]; then
            hash=$(sha256sum "$component")
            printf '%s %s\n' "${component##*/}" "${hash%% *}"
        fi
    done
    dmesg | awk '
        NR == 1 && match($0, /\[[ ]*[0-9.]+\]/) {first=substr($0,RSTART,RLENGTH); gsub(/ /,"",first)}
        /WARNING:|BUG:|Oops:|NETDEV WATCHDOG|page allocation failure|Out of memory|oom-kill|DMA-API:/ ||
        (tolower($0) ~ /mt79|mtk|wed|wdma/ && tolower($0) ~ /reset|timeout|hang|crash|failed|error/) {n++}
        END {if (!NR || first !~ /^\[[0-9.]+\]$/) exit 1; print "first", first; print "alerts", n+0}'
    cat /proc/buddyinfo
}

sample() {
    read -r up rest < /proc/uptime
    printf 'uptime %s\n' "$up"
    awk '/^cpu[01]? / {print}' /proc/stat
    awk '/^(MemTotal|MemAvailable|MemFree|Slab|SUnreclaim|Cached|AnonPages|Shmem|VmallocUsed|KernelStack|PageTables):/ {print $1, $2}' /proc/meminfo
}

flows() {
    sample
    # No MAC addresses, unrelated destinations or DMA addresses on stdout.
    awk -v peer="$peer" '
        $2=="BND" && $4=="5T" && (index($5, "orig=" peer "->")==1 || substr($5,length($5)-length(peer)-1)=="->" peer) {
            printf "%s %s %s", $1,$3,$5
            for(i=6;i<=NF;i++) if ($i ~ /^(new|ib1|ib2|packets|bytes)=/) printf " %s",$i
            print ""
        }' /sys/kernel/debug/ppe0/bind
    awk '
        /^WED_(WDMA_RX_MIB\([01]\)|RTQM_Q2B_MIB|RX_BM_PTR|RX_BM_ERR_STS) / {print $1,$2}
        FILENAME ~ /rxinfo$/ && /^(WPDMA_RX[01]|WED_(WPDMA_)?RING_RX_DATA\([01]\)) (CNT|CIDX|DIDX) / {
            print $1 "_" $2,$3
        }' "$wed/txinfo" "$wed/rxinfo"
    capacity
}

capacity() {
    if [ -r "$wed/memory" ]; then
        awk 'NF == 2 && $1 ~ /^[a-z0-9_]+$/ && $2 ~ /^[0-9]+$/ {print "memory",$1,$2}' "$wed/memory"
    fi
}

while read -r action; do
    case "$action" in
        metadata) metadata ;;
        sample) sample ;;
        flows) flows ;;
        snapshot)
            # Both PHYs present the same device-wide IDR and both pools.
            set -- /sys/kernel/debug/ieee80211/phy*/mt76/rx-memory
            [ -r "$1" ] || exit 1
            sample
            capacity
            echo END
            cat "$1" ;;
        *) exit 2 ;;
    esac
    echo END
done
