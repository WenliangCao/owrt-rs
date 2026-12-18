#!/bin/sh
# PID 1 in a disposable RAM-only VM. No host services or devices.
[ "$$" = 1 ] && [ -f /etc/owrt-config-lab ] || exit 99
export PATH=/bin:/sbin:/usr/bin:/usr/sbin
exec </dev/null >/dev/console 2>&1
trap 'echo "HANDOFF exit=$?"; poweroff -f' EXIT
set -eu
mount -t proc proc /proc
mount -t sysfs sysfs /sys
grep -qw owrt_config_lab=1 /proc/cmdline
mkdir -p /var/run/ubus /tmp/initd /tmp/.uci /var/run/rpcd /var/lock
printf "config system 'core'\n option hostname 'Atlas'\n option timezone 'GMT0'\n" >/etc/config/system
printf "config x 'y'\n option value 'one'\n" >/etc/config/second
/sbin/ubusd &
wait_for() {
    local n=0
    until "$@" >/dev/null 2>&1; do
        n=$((n + 1)); [ "$n" -le 8 ] || { echo "timeout $1"; exit 2; }
        sleep 1
    done
}
wait_for test -S /var/run/ubus/ubus.sock
/sbin/procd -I /tmp/initd &
wait_for ubus call service list
/sbin/reload_config
/etc/rc.d/S10system boot
/etc/rc.d/S12rpcd boot
wait_for ubus call uci configs
ubus call service list '{"name":"system","verbose":true}' | grep -q '/etc/init.d/system'
touch /tmp/notices
ubus call service set '{"name":"observer","triggers":[["config.change",["if",["eq","package","system"],["run_script","/record","system"]],25],["config.change",["if",["eq","package","second"],["run_script","/record","second"]],25]]}'
sid=$(ubus call session create '{"timeout":180}' | jsonfilter -e '@.ubus_rpc_session')
[ "${#sid}" = 32 ]
req="\"ubus_rpc_session\":\"$sid\""
ubus call session grant "{$req,\"scope\":\"uci\",\"objects\":[[\"system\",\"read\"],[\"system\",\"write\"]]}"
report() {
    local disk rpc live events
    disk=$(uci get system.core.hostname)
    rpc=$(ubus call uci get "{$req,\"config\":\"system\",\"section\":\"core\",\"option\":\"hostname\"}" | jsonfilter -e '@.value')
    live=$(cat /proc/sys/kernel/hostname)
    events=$(grep -c '^system$' /tmp/notices || :)
    echo "HANDOFF $1 disk=$disk rpc=$rpc kernel=$live system-events=$events"
    [ "$disk/$rpc/$live/$events" = "$2/$2/$2/$3" ]
}
set_rpc() {
    ubus call uci set "{$req,\"config\":\"system\",\"section\":\"core\",\"values\":{\"hostname\":\"$1\"}}"
}
set_cli() {
    uci set "system.core.hostname=$1"
    uci commit system
    /sbin/reload_config
}
# The stock trigger waits 1 s before starting S10system. Leave a bounded
# window for negative cases too, so an absent event cannot pass by accident.
report initial Atlas 0
set_rpc Boreal
ubus call uci apply "{$req,\"rollback\":true,\"timeout\":60}"
sleep 3
ubus call uci confirm "{$req}"
report confirmed Boreal 1
set_cli Atlas
sleep 3
report restored Atlas 2
set_cli Atlas
sleep 2
report unchanged Atlas 2
uci set second.y.value=two
uci commit second
set_rpc Cirrus
ubus call uci commit "{$req,\"config\":\"system\"}"
sleep 3
report committed Cirrus 3
# A later consumer misses the direct event. An explicit scan must still
# be able to deliver the change to it like the original scanner does.
ubus call service set '{"name":"late","triggers":[["config.change",["if",["eq","package","system"],["run_script","/record","late"]],25]]}'
/sbin/reload_config
sleep 2
report scanned Cirrus 4
[ "$(grep -c '^late$' /tmp/notices)" = 1 ]
/sbin/reload_config
sleep 2
report consumed Cirrus 4
[ "$(grep -c '^late$' /tmp/notices)" = 1 ]
[ "$(grep -c '^second$' /tmp/notices)" = 1 ]
set_rpc Drift
ubus call uci apply "{$req,\"rollback\":true,\"timeout\":60}"
sleep 3
report tentative Drift 5
ubus call uci rollback "{$req}"
sleep 3
[ "$(cat /proc/sys/kernel/hostname)" = Cirrus ]
[ "$(uci get system.core.hostname)" = Cirrus ]
ubus call uci changes "{$req,\"config\":\"system\"}" | grep -q Drift
# Keep live connections intact, but fail the scanner's next connect.
[ "$(grep -c '^system$' /tmp/notices)" = 6 ]
mv /var/run/ubus/ubus.sock /var/run/ubus/held
rc=0
/sbin/reload_config || rc=$?
mv /var/run/ubus/held /var/run/ubus/ubus.sock
[ "$rc" = 2 ]
[ -f /var/run/rpcd-rs/reload-claimed/system ]
/sbin/reload_config
sleep 2
[ ! -e /var/run/rpcd-rs/reload-claimed/system ]
[ "$(grep -c '^system$' /tmp/notices)" = 7 ]
[ "$(cat /proc/sys/kernel/hostname)" = Cirrus ]
ubus call uci changes "{$req,\"config\":\"system\"}" | grep -q Drift
echo 'HANDOFF recovered kernel=Cirrus draft=Drift system-events=7'
