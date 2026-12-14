#!/bin/sh
# S3. Sourced inside a disposable Oracle namespace; all paths private tmpfs.
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] && [ -p /proc/kmsg ] || exit 125
mkdir /tmp/wrap /etc/modules.d /tmp/owner
cp /tmp/test/rc.common /etc/rc.common; sha256sum /etc/rc.common
printf "config extra 'e'\n" >/etc/config/extra
uci set extra.e.other=edit
printf 'ENABLED=1\n' >/etc/owrt-s4.conf
printf 'mt7915e wed_enable=1\n' >/etc/modules.d/mt7915e
cat >/tmp/wrap/uci <<'WRAP'
#!/bin/sh
set -eu
printf '%s\n' "$*" >>/tmp/ops
case "$FAULT/$*" in
    add/add_list*=tx_queue_data2_cwmin=*|steady_add/add_list*=tx_queue_data2_cwmin=*|\
    strip/*del_list*=tx_queue_data2_cwmin=*|burst/set*tx_queue_data2_burst=*|\
    hfo/set*flow_offloading_hw=*|band/*get*radio.band|late_read/*show*hostapd_options)
        if [ "$FAULT" != late_read ] || [ "$(grep -c 'show .*hostapd_options' /tmp/ops)" = 2 ]; then
            echo injected >>/tmp/hit; exit 1
        fi;;
    delta/add_list*=tx_queue_data2_cwmin=*)
        mv /tmp/.uci /tmp/original; touch /tmp/.uci
        rc=0; /sbin/uci "$@" || rc=$?
        rm /tmp/.uci; mv /tmp/original /tmp/.uci
        echo real-$rc >>/tmp/hit
        exit "$rc";;
    fw_busy/'commit firewall'|wifi_busy/'commit wireless'|steady_busy/'commit wireless')
        target=/etc/config/$2
        mount -o bind "$target" "$target"
        rc=0; /sbin/uci "$@" || rc=$?
        umount "$target"
        echo real-$rc >>/tmp/hit
        exit "$rc";;
    racing/set*tx_queue_data2_burst=*|late/'commit wireless')
        /sbin/uci delete wireless.radio.hostapd_options
        /sbin/uci add_list wireless.radio.hostapd_options=replace
        /sbin/uci commit wireless
        echo replace >>/tmp/hit;;
esac
exec /sbin/uci "$@"
WRAP
chmod +x /tmp/wrap/uci
inode() { ls -i "$1" | awk '{print $1}'; }
values() {
    base=$1
    echo "$2" "$(uci -q -c "$base" get firewall.f.flow_offloading_hw || echo none)" \
      "$(uci -q -c "$base" get firewall.f.other || echo none)" \
      "$(uci -q -c "$base" get wireless.radio.other || echo none)" \
      "$(uci -q -c "$base" get wireless.radio.tx_queue_data2_burst || echo none)" \
      "$(uci -q -c "$base" get wireless.radio.hostapd_options || echo none)"
}
for script in V M; do
    cp /tmp/test/s4$script /tmp/init
    sha256sum /tmp/init

    for fault in stable pending add delta steady_add strip burst hfo band late_read fw_busy wifi_busy steady_busy racing late; do
        printf "config defaults 'f'\n option flow_offloading 1\n option flow_offloading_hw 0\n" >/etc/config/firewall
        printf "config wifi-device 'radio'\n option band '5g'\n list hostapd_options 'keep'\n" >/etc/config/wireless
        case "$fault" in
            stable|steady*|pending|racing|late|late_read)
                for v in aifs=4 cwmin=31 cwmax=255; do echo " list hostapd_options 'tx_queue_data2_$v'"; done >>/etc/config/wireless
                echo " option tx_queue_data2_burst 0" >>/etc/config/wireless;;
            strip) echo " list hostapd_options 'tx_queue_data2_cwmin=19'" >>/etc/config/wireless;;
        esac
        case "$fault" in
            pending|add|delta|fw_busy|wifi_busy)
                uci set firewall.f.other=edit; uci set wireless.radio.other=edit;;
        esac
        uci -P /tmp/owner set wireless.radio.outside=owner
        for attempt in first retry; do
            active=$fault; [ "$attempt" = first ] || active=none
            echo case "$script" "$fault" "$attempt"
            a=$(inode /etc/config/firewall); b=$(inode /etc/config/wireless)
            : >/tmp/hit; : >/tmp/ops
            rc=0; PATH=/tmp/wrap:$PATH FAULT=$active sh /etc/rc.common /tmp/init configure || rc=$?
            echo calls "$rc" "$(wc -l </tmp/ops)" "$(cat /tmp/hit)"
            x=0; y=0
            [ "$a" = "$(inode /etc/config/firewall)" ] || x=1
            [ "$b" = "$(inode /etc/config/wireless)" ] || y=1
            echo files "$x" "$y" "$(uci changes firewall | wc -l)" "$(uci changes wireless | wc -l)"
            values /etc/config effective
            mkdir -p /tmp/saved
            if [ -d /tmp/.uci ]; then mv /tmp/.uci /tmp/saved/; fi
            values /etc/config disk
            if [ -d /tmp/saved/.uci ]; then rmdir /tmp/.uci 2>/dev/null || :; mv /tmp/saved/.uci /tmp/; fi
            [ "$(uci -P /tmp/owner get wireless.radio.outside)" = owner ]
            [ "$(uci changes extra | wc -l)" = 1 ]
            ! grep -q outside /etc/config/wireless || exit 3
            ! grep -q other /etc/config/extra || exit 3
            echo separate 1 1
            cat /tmp/ops
        done
        [ -z "$(uci changes firewall)$(uci changes wireless)" ] || exit 4
        uci -P /tmp/owner revert wireless
    done
done
