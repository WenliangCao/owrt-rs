#!/bin/sh
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[ "${OWRT_BENCH_NAMESPACE-}" = 1 ] && [ "$$" = 2 ] && [ "$(ls /sys/class/net)" = lo ] && [ -p /proc/kmsg ] || exit 125
[ ! -e /dev/watchdog ] && [ ! -e /dev/log ] && [ ! -e /var/run/ubus/ubus.sock ] || exit 125
[ -z "$(ls -A /etc/config)" ] || exit 125
ip link set lo up
version=$2
bus=/sbin/ubusd; network=/sbin/netifd; rpc=/sbin/rpcd; supervisor=/sbin/procd
if [ "$RPC_ONLY" = R ]; then rpc=/tmp/test/rpcd-rs; fi
if [ "$version" = M ]; then
    bus=/tmp/test/ubusd-rs; network=/tmp/test/netifd-rs; rpc=/tmp/test/rpcd-rs; supervisor=/tmp/test/procd-rs
    mount -o bind /tmp/test/reload_config_rs /sbin/reload_config
    mount -o bind /tmp/test/uci-rs /sbin/uci
fi
if [ "$version" = H ]; then
    mount -o bind /usr/libexec/owrt-stock/sbin/reload_config /sbin/reload_config
    mount -o bind /usr/libexec/owrt-stock/sbin/uci /sbin/uci
fi
sha256sum /sbin/uci /sbin/reload_config /bin/ubus
if [ "$TASK" = lock ]; then
    config=/etc/config/work
    for mode in control switch; do
        printf "config probe 'data'\n option value 'old'\n" >"$config"
        exec 9<"$config"; flock -x 9
        uci get work.data.value 9<&- >/tmp/value & reader=$!
        # Check the waiter, not a fixed delay between open and rename.
        blocked=0
        for _ in $(seq 1 128); do
            grep -q locks_lock_inode_wait /proc/$reader/wchan || continue
            for fd in /proc/$reader/fd/*; do
                if [ "$(readlink "$fd")" = "$config" ]; then blocked=1; break 2; fi
            done
        done
        [ "$blocked" = 1 ] || { echo no-waiter; exit 1; }
        if [ "$mode" = switch ]; then
            printf "config probe 'data'\n option value 'new'\n" >/etc/config/.next
            mv /etc/config/.next "$config"
        fi
        flock -u 9; exec 9<&-
        rc=0; wait "$reader" || rc=$?
        echo handoff "$mode" "$blocked" "$rc" "$(cat /tmp/value)" "$(uci get work.data.value)"
    done
    exit
fi
if [ "$TASK" = defaults ]; then . /tmp/test/night_config_defaults.sh; exit; fi
if [ "$TASK" = overlay ]; then . /tmp/test/night_config_overlay.sh; exit; fi
if [ "$TASK" = s4 ]; then . /tmp/test/night_config_s4.sh; exit; fi
mkdir -p /tmp/resolv.conf.d /tmp/initd
printf "config interface 'probe'\n option proto 'static'\n option device 'lo'\n option ipaddr '192.0.2.10'\n option netmask '255.255.255.255'\n" >/etc/config/network
cat >/tmp/trigger <<'SCRIPT'
#!/bin/sh
rc=0
if [ -f /tmp/reject ]; then rc=17; else ubus -t 2 call network reload || rc=$?; fi
echo "$rc" >>/tmp/triggers
exit "$rc"
SCRIPT
: >/tmp/triggers; : >/tmp/notifications
wait_for() { ubus -t 3 wait_for "$1"; }
start_service() {
    "$supervisor" -I /tmp/initd & procd=$!
    wait_for service; sha256sum /proc/$procd/exe
    ubus subscribe service >>/tmp/notifications & sub=$!
    if [ "$TASK" != gap ]; then install_rule; fi
    sleep 1
}
install_rule() {
    ubus call service set '{"name":"observer","triggers":[["config.change",[["if",["eq","package","network"],[["run_script","/bin/sh","/tmp/trigger"]]]],100]]}'
}
"$bus" & daemon=$!
sleep 1
ubus list >/dev/null
"$network" -S & net=$!
wait_for network.interface.probe
sha256sum /proc/$daemon/exe /proc/$net/exe
sleep 1
mkdir /tmp/www; echo live >/tmp/www/check
chmod 755 /tmp/www; chmod 644 /tmp/www/check
/usr/sbin/uhttpd -f -h /tmp/www -p 0.0.0.0:8080 & web=$!
sleep 1
sha256sum /proc/$web/exe
event='{"type":"config.change","data":{"package":"network"}}'
step() {
    label=$1; delay=$2; shift 2
    echo step "$label"
    rc=0; "$@" 2>>/tmp/step.err || rc=$?
    sleep "$delay"
    echo status "$rc" "$(uci changes network | wc -l)" "$(uci get network.probe.ipaddr)" "$(sha256sum /var/run/config.md5 | cut -d' ' -f1)"
    if [ -n "${id-}" ]; then echo draft "$(draft)"; fi
    if [ -e /etc/config/second ]; then
        echo pair "$(uci get second.item.flag)" "$(ls /var/run/rpcd-rs/snapshot-files/ 2>/dev/null | wc -l)" "$(grep '"config.change":' /tmp/notifications | grep -c second || :)"
    fi
    echo events "$(wc -l </tmp/triggers)" "$(grep -c '"event.trigger"' /tmp/notifications || :)" "$(grep -c '"config.change":' /tmp/notifications || :)" "$(tail -1 /tmp/triggers)"
    echo service "$(ubus list | grep -cx service || :)"
    echo kernel "$(ip -4 addr show dev lo | awk '/inet 192.0.2./{print $2}')"
    for host in 10 11 12 13; do
        if wget -q -T 1 -O - "http://192.0.2.$host:8080/check" 2>/dev/null | grep -qx live; then echo live "$host"; fi
    done
    ubus call network.interface.probe status | grep 'address\|"up"'
}
reload() {
    if [ "$version" = H ]; then /sbin/reload_config; else /sbin/reload_config --trace-stderr 2>&1; fi
}
case "$TASK" in
    busy|missing|full|partial) printf "config demo 'item'\n option flag 'old'\n" >/etc/config/second;;
esac
if [ "$TASK" != direct ]; then
    "$rpc" & worker=$!
    wait_for uci; sha256sum /proc/$worker/exe
fi
step base 0 reload
case "$TASK" in
direct)
    uci set network.probe.ipaddr=192.0.2.11
    step missing 0 reload
    start_service
    step retry 2 reload
    uci commit network
    step commit 2 reload
    step manual 2 ubus call service event "$event"
    uci set network.probe.ipaddr=192.0.2.12; uci commit network
    step fresh 2 reload
    touch /tmp/reject
    uci set network.probe.ipaddr=192.0.2.13; uci commit network
    step reject 2 reload
    rm /tmp/reject
    step retry2 2 reload
    step rescue 2 ubus call service event "$event"
    ;;
gap)
    start_service
    uci set network.probe.ipaddr=192.0.2.11
    step no_rule 2 ubus call uci commit '{"config":"network"}'
    install_rule
    step registered 4 true
    step repair 2 ubus call service event "$event"
    ;;
rpc)
    uci set network.probe.ipaddr=192.0.2.11; uci commit network
    step delayed 3 ubus call uci reload_config
    start_service
    step retry 4 ubus call uci reload_config
    step manual 2 ubus call service event "$event"
    kill -9 "$procd"; wait "$procd" || :
    kill "$sub" 2>/dev/null || :; wait "$sub" || :
    uci set network.probe.ipaddr=192.0.2.12
    step rpc_commit 0 ubus call uci commit '{"config":"network"}'
    start_service
    step auto 3 true
    step sync 2 reload
    ;;
apply|busy|missing|full|partial)
    id=$(ubus call session create | jsonfilter -e '@.ubus_rpc_session')
    [ -n "$id" ]
    user="\"ubus_rpc_session\":\"$id\""
    ubus call session grant "{$user,\"scope\":\"uci\",\"objects\":[[\"network\",\"read\"],[\"network\",\"write\"],[\"second\",\"read\"],[\"second\",\"write\"]]}"
    edit() {
        ubus call uci set "{$user,\"config\":\"network\",\"section\":\"probe\",\"values\":{\"ipaddr\":\"192.0.2.$1\"}}"
    }
    draft() {
        ubus call uci get "{$user,\"config\":\"network\",\"section\":\"probe\",\"option\":\"ipaddr\"}" | jsonfilter -e '@.value'
    }
    if [ "$TASK" != apply ]; then
        edit 11
        ubus call uci set "{$user,\"config\":\"second\",\"section\":\"item\",\"values\":{\"flag\":\"new\"}}"
        if [ "$TASK" = partial ]; then
            start_service
            mount -o bind /etc/config/second /etc/config/second
            step partial 2 ubus call uci apply "{$user,\"rollback\":true,\"timeout\":4}"
            umount /etc/config/second
            step restored 6 true
            step late 0 ubus call uci confirm "{$user}"
            kill -0 "$sub"; kill -0 "$web"; cat /tmp/notifications
            exit
        fi
        step pair 0 ubus call uci apply "{$user,\"rollback\":true,\"timeout\":12}"
        saved=/var/run/rpcd-rs/snapshot-files/network
        [ -s "$saved" ] && [ -s /var/run/rpcd-rs/snapshot-files/second ] || exit 2
        case "$TASK" in
            missing) mv "$saved" /tmp/saved;;
            busy) mount -o bind /etc/config/network /etc/config/network;;
        esac
        step undo 0 ubus call uci rollback "{$user}"
        start_service
        step held 3 true
        case "$TASK" in
            missing) mkdir -p /var/run/rpcd-rs/snapshot-files; mv /tmp/saved "$saved";;
            busy) umount /etc/config/network;;
        esac
        step repaired 5 true
        step replay 1 ubus call uci rollback "{$user}"
        kill -0 "$sub"; kill -0 "$web"; cat /tmp/notifications
        exit
    fi
    edit 11; step private 0 true
    step apply 0 ubus call uci apply "{$user,\"rollback\":true,\"timeout\":8}"
    start_service
    step auto 3 true
    step confirm 4 ubus call uci confirm "{$user}"
    edit 12
    step timed 1 ubus call uci apply "{$user,\"rollback\":true,\"timeout\":3}"
    step expired 5 true
    step late 0 ubus call uci confirm "{$user}"
    step replay 2 ubus call uci apply "{$user,\"rollback\":true,\"timeout\":6}"
    step undo 2 ubus call uci rollback "{$user}"
    ;;
esac
kill -0 "$sub"; kill -0 "$web"
cat /tmp/notifications
