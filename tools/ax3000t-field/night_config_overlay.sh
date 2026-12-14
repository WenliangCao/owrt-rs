#!/bin/sh
# S5, only inside the same Oracle test namespace as S3.
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] && [ -p /proc/kmsg ] || exit 125
mkdir /etc/modules.d
cp /tmp/test/rc.common /etc/rc.common; sha256sum /etc/rc.common
printf 'ENABLED=1\n' >/etc/owrt-s4.conf
printf 'mt7915e wed_enable=1\n' >/etc/modules.d/mt7915e
inode() { ls -i "$1" | awk '{print $1}'; }
for script in V M; do
    cp /tmp/test/s4$script /tmp/init
    sha256sum /tmp/init
    for mode in get commit same stable drift pending busy; do
        root=/tmp/layer-$script-$mode
        mkdir -p "$root/lower" "$root/upper" "$root/work"
        w=$root/lower/wireless
        printf "config defaults 'f'\n option flow_offloading 1\n option flow_offloading_hw 1\n" >"$root/lower/firewall"
        printf "config wifi-device 'radio'\n option band '5g'\n option tx_queue_data2_burst 0\n list hostapd_options 'keep'\n" >"$w"
        if [ "$mode" != drift ]; then
            for v in aifs=4 cwmin=31 cwmax=255; do echo " list hostapd_options 'tx_queue_data2_$v'"; done >>"$w"
        fi
        old=$(sha256sum "$w")
        mount -t overlay overlay -o "lowerdir=$root/lower,upperdir=$root/upper,workdir=$root/work" /etc/config
        grep -q ' /etc/config overlay ' /proc/mounts
        file=/etc/config/wireless
        initial=$(inode "$file")
        [ ! -e "$root/upper/wireless" ]
        case "$mode" in
            pending|busy) uci set wireless.radio.owner=edit;;
        esac
        if [ "$mode" = busy ]; then mount -o bind "$file" "$file"; fi
        previous=none
        for pass in first retry; do
            rc=0
            case "$mode" in
                get) uci get wireless.radio.band >/dev/null || rc=$?;;
                commit) uci commit wireless || rc=$?;;
                same) uci set wireless.radio.tx_queue_data2_burst=0; uci commit wireless || rc=$?;;
                *) sh /etc/rc.common /tmp/init configure || rc=$?;;
            esac
            if [ "$mode/$pass" = busy/first ]; then umount "$file"; fi
            upper=absent
            if [ -e "$root/upper/wireless" ]; then
                cmp "$file" "$root/upper/wireless"
                current=$(inode "$root/upper/wireless")
                if [ "$previous" = none ]; then upper=first
                elif [ "$previous" = "$current" ]; then upper=kept
                else upper=replaced; fi
                previous=$current
            fi
            fw=0; [ ! -e "$root/upper/firewall" ] || fw=1
            after=$(inode "$file")
            swap=0; [ "$initial" = "$after" ] || swap=1
            initial=$after
            [ "$old" = "$(sha256sum "$w")" ]
            echo overlay "$script" "$mode" "$pass" "$rc" "$swap" "$upper" "$fw" \
              "$(uci changes wireless | wc -l)" "$(grep -c 'owner.*edit' "$file" || :)" \
              "$(grep -c 'hostapd_options.*tx_queue_data2' "$file" || :)" "$(sha256sum "$file" | cut -d' ' -f1)"
        done
        [ -z "$(uci changes firewall)$(uci changes wireless)" ] || exit 4
        umount /etc/config
    done
done
