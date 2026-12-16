#!/bin/sh
# Replay defaults and shutdown reconciliation as an unprivileged user off-device.
# No networking, live service actions, system sync or device access.
set -eu
[ "$#" = 2 ] && [ "$(id -u)" != 0 ] && [ ! -e /etc/openwrt_release ] ||
    { echo "usage: s4-defaults.sh V0.4.1_EXTRACTED_ROOT CURRENT_AARCH64_UCI" >&2; exit 2; }
V=$(realpath -e "$1")
M=$(realpath -e "$2")
Q=$(command -v qemu-aarch64)
image=$(realpath -e "$(dirname "$0")/../../packaging/image/mt7981b")
for pkg in wireless firewall; do
    [ ! -e "/tmp/.uci/$pkg" ] && [ ! -L "/tmp/.uci/$pkg" ] || exit 2
done
(cd "$V" && sha256sum --check --quiet <<'PINS'
aeeda86015e809106a5d247fd8504ac45e01bde0711f4d80af60fc2885ee923a  bin/busybox
8afe4bccb74f595fd45e3c499c1e7e2520ac03c0881f439a8ccb994bf8d3ee5b  lib/ld-musl-aarch64.so.1
a808d6aeff85a7ba31c8a87dda9496692b0b1b349a6012404f4a76d1fbbe4063  lib/libubox.so.20260213
bdfc94c8daca8c900e48bdd41c7c0f134ac92d1d1831a20c9b0179c8232fe5b0  lib/libuci.so.20250120
abbdeeab1b7811aa48667860a91843a7d0be14b831b0378f8d115ced16998a5a  sbin/uci
050e9ab320b794f636174536ca4dbca2f615a1c6c37bc19e9ca06bfd6d6e7278  usr/libexec/owrt-stock/sbin/uci
dd8ae95c78d10cccf78cb487874f163ace4c1ee14dace05fe28393b19ba639e4  etc/rc.common
d46ef875240d6ed2d82b6c4c0d7852ba6b8677c9aa07bab0b202101b1f1c8e58  etc/init.d/boot
9517db82e694624559c41f3773f3f18bf5d3cd1b0ffc41bfb514fa2c08d08062  lib/functions.sh
afb750abd9c4b4eeb1e8dc5eb9f66c7d47774782494f2c168183390803db3b91  lib/functions/service.sh
PINS
)
lab=$(mktemp -d)
trap 'chmod -R u+w "$lab"; rm -rf "$lab"' EXIT
mkdir "$lab/bin"
for app in ls basename rm rmdir cat awk mktemp mv chmod sha256sum; do
    printf '#!/bin/sh\nexec "$Q" -L "$V" "$V/bin/busybox" %s "$@"\n' "$app" >"$lab/bin/$app"
done
# Only a temporary directory, never /etc/config, becomes unwritable.
cat >"$lab/bin/uci" <<'STUB'
#!/bin/sh
args=$*
if [ "$1" = -t ]; then
    case "$2" in "$U"/tmp/*) args=${args#"-t $2 "} ;; *) exit 98 ;; esac
fi
printf '%s\n' "$args" >>"$U/calls"
case "$FAULT:$args" in
    "off-concurrent:-q show wireless.r")
        # Another CLI commits a new value after S4 selected its radio.
        "$Q" -L "$V" "$CLI" -c "$U/config" -C "$U/override" -t "$U/delta" set wireless.r.country=DE || exit 99
        "$Q" -L "$V" "$CLI" -c "$U/config" -C "$U/override" -t "$U/delta" commit wireless || exit 99
        : >"$U/injected" ;;
    "stuck:commit wireless"|"transient:commit wireless"|"stuck:commit"|"masked:commit")
        /bin/chmod 555 "$U/config" || exit 99 ;;
    "off-read:-q get wireless.r.hostapd_options"|"off-burst:-q delete wireless.r.tx_queue_data2_burst"|\
    "off-commit:commit wireless"|"off-changes:-q changes wireless"|\
    "list:-q show wireless"|"band:-q get wireless.r.band"|"readback:-q get wireless.r.tx_queue_data2_burst"|\
    "firewall:commit firewall"|"burst:set wireless.r.tx_queue_data2_burst=0"|\
    "delta:add_list wireless.r.hostapd_options=tx_queue_data2_cwmin=31")
        : >"$U/injected"; exit 1 ;;
    "off-fw-read:-q get firewall.@defaults[0].flow_offloading_hw")
        # Fail once only. Later reads in the same run succeed.
        [ -e "$U/injected" ] || { : >"$U/injected"; exit 1; } ;;
    "off-unpublished:commit wireless"|"off-fw-unpublished:commit firewall"|\
    "silent:add_list wireless.r.hostapd_options=tx_queue_data2_cwmin=31"|"pending:commit wireless")
        : >"$U/injected"; exit 0 ;;
esac
"$Q" -L "$V" "$CLI" -c "$U/config" -C "$U/override" -t "$U/delta" "$@"
rc=$?
if [ ! -w "$U/config" ]; then
    /bin/chmod 755 "$U/config" || exit 99
    if [ "$*" = 'commit wireless' ] || [ "$FAULT" = masked ]; then
        echo "$rc" >"$U/injected"
    fi
fi
exit "$rc"
STUB
chmod 700 "$lab"/bin/*
# Keep the release's subshell/exit rule and trailing global commit. Only
# the unneeded system helpers, defaults directory, and sync are replaced.
sed -n '/^uci_apply_defaults() {/,/^}/{
    /\. \/lib\/functions\/system.sh/d
    s|/etc/uci-defaults|"$U/defaults"|
    s/^[[:space:]]*sync$/:/
    p
}' "$V/etc/init.d/boot" >"$lab/run"
cat >>"$lab/run" <<'EOF'
s4() {
    "$Q" -L "$V" "$V/bin/busybox" sh "$V/etc/rc.common" "$U/init" "$@"
    rc=$?
    echo "$rc" >>"$U/rc"
    return "$rc"
}
uci_apply_defaults
EOF
# Keep the boot and toggle entries but replace all live effects with a marker.
sed -n '1,/^find_active_5g_conf() {/ { /^find_active_5g_conf() {/!p; }
    /^start() {/,/^}/p
    /^on() {/,/^}/p
    /^off() {/,/^}/p
    /^configure() {/,/^}/p' "$image/owrt-s4.init" |
    sed 's|/etc/owrt-s4.conf|$U/conf|g; s|/etc/modules.d/mt7915e|$U/module|g;
         s|/etc/config/wireless|$U/config/wireless|g; s|/var/run/uci/|$U/override/|g;
         s|/sys/module/mt7915e/parameters/wed_enable|$U/wed|g' >"$lab/init"
echo 'apply_live() { echo called >>"$U/live"; }' >>"$lab/init"
sed 's|/etc/init.d/owrt-s4 |s4 |g' "$image/07-owrt-s4" >"$lab/hook"
! grep -E '^[^#]*(/sys/|/etc/|/var/run/)' "$lab/init" "$lab/hook" || exit 2

run() {
    env -i PATH="$lab/bin" TMPDIR="$U/tmp" Q="$Q" V="$V" IPKG_INSTROOT="$V" U="$U" CLI="$cli" FAULT="$1" \
        "$Q" -L "$V" "$V/bin/busybox" sh "$lab/run" 2>>"$U/log"
}
s4_entry() {
    env -i PATH="$lab/bin" TMPDIR="$U/tmp" Q="$Q" V="$V" IPKG_INSTROOT="$V" U="$U" CLI="$cli" FAULT="$fault" \
        "$Q" -L "$V" "$V/bin/busybox" sh "$V/etc/rc.common" "$U/init" "$@"
}
edit() {
    "$Q" -L "$V" "$cli" -c "$U/config" -C "$U/override" -t "$U/delta" "$@"
}
for tag in C V M; do
    case "$tag" in
        C) cli="$V/usr/libexec/owrt-stock/sbin/uci" ;;
        V) cli="$V/sbin/uci" ;;
        M) cli="$M" ;;
    esac
    for fault in ok stuck transient delta burst firewall silent pending list band readback off stock no5g masked unrelated off-1 off-on off-true off-yes; do
        echo "testing $tag $fault"
        U="$lab/$tag-$fault"
        mkdir -p "$U/tmp" "$U/defaults" "$U/config" "$U/override" "$U/delta"
        cp "$lab/init" "$U/init"
        cp "$lab/hook" "$U/defaults/07-owrt-s4"
        cp "$image/owrt-s4.conf" "$U/conf"
        echo mt7915e >"$U/module"
        printf "config defaults\n option flow_offloading '0'\n option flow_offloading_hw '0'\n" >"$U/config/firewall"
        printf "config wifi-device 'r'\n option band '5g'\n list hostapd_options 'keep=on'\n" >"$U/config/wireless"
        case "$fault" in
            off|off-*|stock)
                if [ "$fault" != stock ]; then
                    echo ENABLED=0 >>"$U/conf"
                    if [ "$fault" != off ]; then
                        sed -i "s/flow_offloading_hw '0'/flow_offloading_hw '${fault#off-}'/" "$U/config/firewall"
                    fi
                else
                    echo EDCA_MODE=stock >>"$U/conf"
                fi
                printf " list hostapd_options 'tx_queue_data2_aifs=3'\n option tx_queue_data2_burst '2'\n" >>"$U/config/wireless" ;;
            masked)
                # The read overlay hides the physical 5 GHz radio. The
                # trailing global commit must fail, not the earlier firewall commit.
                "$Q" -L "$V" "$cli" -c "$U/config" -C "$U/override" -t "$U/delta" set wireless.r.band=2g
                [ -s "$U/delta/wireless" ] ;;
            unrelated)
                sed -i 's/keep=on/nas_identifier=tx_queue_data2_home/' "$U/config/wireless" ;;
            no5g) sed -i "s/'5g'/'2g'/" "$U/config/wireless" ;;
        esac
        run "$fault"
        case "$fault" in
          off|off-*|stock|no5g)
            case "$fault" in off-*) grep -q "flow_offloading_hw '0'" "$U/config/firewall" ;; esac
            [ "$(cat "$U/rc")" = 0 ] && [ ! -e "$U/defaults/07-owrt-s4" ] || exit 1
            grep -q "list hostapd_options 'keep=on'" "$U/config/wireless"
            ! grep -q tx_queue_data2_ "$U/config/wireless" || exit 1
            continue ;;
          ok|unrelated) ;;
          *)
            [ -e "$U/injected" ]
            case "$fault" in stuck|transient) [ "$(cat "$U/injected")" = 1 ] ;; esac
            [ "$(cat "$U/rc")" = 1 ] && [ -f "$U/defaults/07-owrt-s4" ] ||
                { cat "$U/calls" "$U/log" >&2; exit 1; }
            if [ "$fault" = masked ]; then
                grep -q 'I/O error' "$U/log"
                grep -q "band '5g'" "$U/config/wireless"
                ! grep -q tx_queue_data2_ "$U/config/wireless" || exit 1
                # Only this disposable boot's volatile delta is lost.
                mv "$U/delta" "$U/delta-old"
                mkdir "$U/delta"
            fi
            run retry ;;
        esac
        [ "$(tail -1 "$U/rc")" = 0 ] && [ ! -e "$U/defaults/07-owrt-s4" ] || exit 1
        [ ! -s "$U/delta/wireless" ] && [ ! -s "$U/delta/firewall" ] || exit 1
        [ "$(cat "$U/module")" = 'mt7915e wed_enable=1' ]
        [ "$(grep -c "flow_offloading.*'1'" "$U/config/firewall")" = 2 ]
        grep -q "tx_queue_data2_burst '0'" "$U/config/wireless"
        keep=keep=on
        [ "$fault" != unrelated ] || keep=nas_identifier=tx_queue_data2_home
        [ "$(awk '/list hostapd_options/{print $3}' "$U/config/wireless")" = "'$keep'
'tx_queue_data2_aifs=4'
'tx_queue_data2_cwmin=31'
'tx_queue_data2_cwmax=255'" ]
    done
    # Start after 07 has retired. Exercise the real off and S98 entries on
    # copies of the successful defaults case, with no live radio or module.
    for fault in off-delete off-band off-read off-burst off-commit off-unpublished off-changes \
                 off-override off-conflict off-committed off-other off-cancel off-clean off-absent off-no5g \
                 off-fw-staged off-fw-read off-fw-unpublished off-concurrent off-custom off-retry; do
        echo "testing $tag $fault"
        U="$lab/$tag-$fault"
        cp -R "$lab/$tag-ok" "$U"
        [ ! -e "$U/defaults/07-owrt-s4" ]
        echo N >"$U/wed"
        printf "config wifi-device 'other'\n option band '2g'\n" >>"$U/config/wireless"
        radio="$U/config/wireless"
        grep -q tx_queue_data2_burst "$radio"
        case "$fault" in
            off-delete|off-conflict|off-cancel) edit delete wireless.r ;;
            off-band) edit set wireless.r.band=2g ;;
            off-other) edit set wireless.r.country=DE ;;
            off-fw-staged) edit set 'firewall.@defaults[0].extra=keep' ;;
            off-retry) edit set wireless.r.band=2g ;;
            off-custom)
                edit add_list 'wireless.r.hostapd_options=tx_queue_data3_cwmin=15'
                edit add_list 'wireless.r.hostapd_options=nas_identifier=Home tx_queue_data2_test'
                edit commit wireless ;;
            off-override) printf "config wifi-device 'r'\n option band '2g'\n" >"$U/override/wireless" ;;
            off-absent) edit delete wireless.r.hostapd_options; edit commit wireless ;;
            off-no5g) edit delete wireless.r; edit commit wireless ;;
        esac
        cp "$radio" "$U/before"
        rc=0
        if [ "$fault" = off-read ]; then
            s4_entry off || rc=$?
        else
            s4_entry off --no-apply || rc=$?
        fi
        grep -qx ENABLED=0 "$U/conf"
        [ ! -e "$U/live" ]
        [ -z "$(ls -A "$U/tmp")" ]
        case "$fault" in
            off-concurrent)
                [ "$rc" = 1 ]; [ -e "$U/injected" ]
                grep -q '^OFF_PENDING=.' "$U/conf"
                [ "$(edit get wireless.r.country)" = DE ]
                grep -q tx_queue_data2_burst "$radio"
                [ ! -s "$U/delta/wireless" ]
                continue ;;
            off-clean|off-no5g|off-absent|off-committed|off-custom)
                [ "$rc" = 0 ]
                ! grep -Eq "(option |list hostapd_options ')tx_queue_data2_" "$radio" || exit 1 ;;
            *)
                [ "$rc" = 1 ] && grep -q '^OFF_PENDING=.' "$U/conf" || exit 1
                cmp "$U/before" "$radio"
                case "$fault" in off-fw-staged|off-override|off-cancel)
                    # on must not publish or hide the edits that blocked off.
                    cp -R "$U/delta" "$U/held"; cp "$U/conf" "$U/held.conf"
                    cp "$U/config/firewall" "$U/held.fw"
                    if s4_entry on --no-apply; then exit 1; fi
                    diff -r "$U/held" "$U/delta"; cmp "$U/held.conf" "$U/conf"
                    cmp "$U/before" "$radio"; cmp "$U/held.fw" "$U/config/firewall" ;;
                esac
                case "$fault" in
                    off-fw-staged)
                        [ "$(edit get 'firewall.@defaults[0].extra')" = keep ]
                        [ -s "$U/delta/firewall" ]
                        edit revert 'firewall.@defaults[0].extra' ;;
                    off-delete|off-band|off-other|off-conflict|off-cancel|off-retry)
                        [ -s "$U/delta/wireless" ]
                        cp "$U/delta/wireless" "$U/staged"
                        if s4_entry boot; then exit 1; fi
                        cmp "$U/staged" "$U/delta/wireless"
                        edit revert wireless.r ;;
                    off-override) rm "$U/override/wireless" ;;
                    *) [ -e "$U/injected" ]
                       [ ! -s "$U/delta/wireless" ] && [ ! -s "$U/delta/firewall" ] || exit 1 ;;
                esac ;;
        esac
        scenario=$fault
        fault=retry
        case "$scenario" in
            off-custom)
                grep -q 'tx_queue_data3_cwmin=15' "$radio"
                grep -q 'nas_identifier=Home tx_queue_data2_test' "$radio" ;;
            off-retry) s4_entry off --no-apply ;;
            off-conflict)
                edit add_list wireless.r.hostapd_options=tx_queue_data2_cwmin=63
                edit commit wireless
                cp "$radio" "$U/edited"
                if s4_entry boot; then exit 1; fi
                cmp "$U/edited" "$radio"
                [ ! -e "$U/live" ]; grep -q '^OFF_PENDING=.' "$U/conf"
                continue ;;
            off-cancel)
                s4_entry on --no-apply
                grep -qx ENABLED=1 "$U/conf"
                ! grep -q '^OFF_PENDING=.' "$U/conf" || exit 1
                grep -q tx_queue_data2_burst "$radio"
                continue ;;
            off-committed)
                # Simulate interruption between wireless commit and clearing
                # the intent. A verified clean result needs no second commit.
                digest=$(sha256sum <"$U/before")
                echo "OFF_PENDING=${digest%% *}" >>"$U/conf" ;;
        esac
        : >"$U/calls"
        s4_entry boot
        ! grep -Eq "(option |list hostapd_options ')tx_queue_data2_" "$radio" || exit 1
        ! grep -q '^OFF_PENDING=.' "$U/conf" || exit 1
        [ ! -s "$U/delta/wireless" ]; [ "$(cat "$U/module")" = mt7915e ]
        [ -z "$(ls -A "$U/tmp")" ]
        [ "$(edit get 'firewall.@defaults[0].flow_offloading_hw')" = 0 ]
        case "$scenario" in
            off-absent|off-no5g) ;;
            *) grep -q 'keep=on' "$radio" ;;
        esac
        if [ "$scenario" = off-committed ]; then ! grep -q 'commit wireless' "$U/calls" || exit 1; fi
        : >"$U/calls"; : >"$U/live"
        s4_entry boot
        ! grep -q wireless "$U/calls" || exit 1
        [ ! -s "$U/live" ]
    done
done
