#!/bin/sh
# S6. Call only the image's defaults function, no boot, services, modules or real sync.
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] && [ -p /proc/kmsg ] || exit 125
mkdir /etc/init.d /etc/modules.d /etc/uci-defaults /tmp/wrap
cp /tmp/test/rc.common /etc/rc.common
sha256sum /etc/rc.common /tmp/test/boot /tmp/test/07-owrt-s4
[ "$(sha256sum /tmp/test/boot | cut -d' ' -f1)" = d46ef875240d6ed2d82b6c4c0d7852ba6b8677c9aa07bab0b202101b1f1c8e58 ]
[ "$(sha256sum /tmp/test/07-owrt-s4 | cut -d' ' -f1)" = c45dbc07c543eb651a538b3919e4d02317f7239171601aef68b0f2c6a2e23386 ]
. /tmp/test/boot
sync() { echo sync >>/tmp/sync; }
cat >/tmp/wrap/uci <<'WRAP'
#!/bin/sh
set -eu
case "$FAULT/$*" in
    noapply/'commit wireless'|transient/'commit wireless'|stuck/'commit wireless')
        mount -o bind /etc/config/wireless /etc/config/wireless
        rc=0; /sbin/uci "$@" || rc=$?
        if [ "$FAULT" != stuck ]; then umount /etc/config/wireless; fi
        echo "$rc" >/tmp/last
        exit "$rc";;
    delta/add_list*=tx_queue_data2_cwmin=*)
        mv /tmp/.uci /tmp/original; touch /tmp/.uci
        rc=0; /sbin/uci "$@" || rc=$?
        rm /tmp/.uci; mv /tmp/original /tmp/.uci
        echo "$rc" >/tmp/insert
        exit "$rc";;
    */'commit wireless'|*/commit)
        rc=0
        if [ "$#" = 1 ]; then
            /sbin/uci "$@" 2>/tmp/errors || rc=$?
            echo "$rc" >/tmp/global
        else
            /sbin/uci "$@" || rc=$?
            echo "$rc" >/tmp/last
        fi
        exit "$rc";;
esac
exec /sbin/uci "$@"
WRAP
chmod +x /tmp/wrap/uci
printf 'ENABLED=1\n' >/etc/owrt-s4.conf
printf 'mt7915e wed_enable=1\n' >/etc/modules.d/mt7915e
hook=/etc/uci-defaults/07-owrt-s4
for script in V M; do
    cp /tmp/test/s4$script /etc/init.d/owrt-s4; chmod +x /etc/init.d/owrt-s4
    sha256sum /etc/init.d/owrt-s4
    for fault in empty neutral reject normal transient stuck delta noapply; do
        printf "config defaults 'f'\n option flow_offloading 1\n option flow_offloading_hw 1\n" >/etc/config/firewall
        printf "config wifi-device 'radio'\n option band '5g'\n list hostapd_options 'keep'\n" >/etc/config/wireless
        printf "config extra 'e'\n" >/etc/config/extra
        uci set extra.e.other=edit
        uci set wireless.radio.owner=edit
        case "$fault" in
            empty|noapply) ;;
            neutral) echo 'exit 0' >"$hook";;
            reject) echo 'exit 1' >"$hook";;
            *) cp /tmp/test/07-owrt-s4 "$hook";;
        esac
        for pass in first again repair; do
            for f in last insert global; do echo - >/tmp/$f; done
            : >/tmp/sync; : >/tmp/errors
            rc=0
            case "$fault/$pass" in
                noapply/first) PATH=/tmp/wrap:$PATH FAULT=$fault /etc/init.d/owrt-s4 on p1l --no-apply || rc=$?;;
                */repair) PATH=/tmp/wrap:$PATH FAULT=none /etc/init.d/owrt-s4 configure || rc=$?;;
                *) ( set +eu; export PATH=/tmp/wrap:$PATH FAULT=$fault; uci_apply_defaults ) || rc=$?;;
            esac
            exists=0; [ ! -e "$hook" ] || exists=1
            if [ "$fault/$pass" = stuck/first ]; then umount /etc/config/wireless; fi
            echo defaults "$script" "$fault" "$pass" "$rc" "$(cat /tmp/last)" "$(cat /tmp/insert)" \
                "$(cat /tmp/global)" "$(grep -c 'I/O error' /tmp/errors || :)" "$(wc -l </tmp/sync)" "$exists" \
                "$(grep -c 'other.*edit' /etc/config/extra || :)" "$(grep -c 'owner.*edit' /etc/config/wireless || :)" \
                "$(grep -c 'hostapd_options.*tx_queue_data2' /etc/config/wireless || :)" \
                "$(uci changes wireless | wc -l)" "$(uci changes extra | wc -l)"
        done
        rm -f "$hook"
        uci revert wireless; uci revert extra
    done
done
