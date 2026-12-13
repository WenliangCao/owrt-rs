#!/bin/sh
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[ "$$" = 2 ] && [ "$(ls /sys/class/net)" = lo ] && [ -p /proc/kmsg ] || exit 125
[ ! -e /dev/watchdog ] && [ ! -e /dev/log ] && [ ! -e /var/run/ubus/ubus.sock ] || exit 125
[ -z "$(ls -A /etc/config)" ] || exit 125
ip link set lo up
echo isolated
case "$1" in
check) echo clean; exit;;
expiry) sleep 60; exit 1;;
esac
if [ "$1" = client ]; then
    case "$2" in
      V) set -- /sbin/udhcpc -f -i lo -t 2 -T 3 -n -s /lib/netifd/dhcp.script;;
      H) set -- /tmp/test/udhcpc-rs -f -i lo -t 2 -T 3 -n -s /lib/netifd/dhcp.script;;
      M) set -- /usr/sbin/odhcp6c -s /lib/netifd/dhcpv6.script lo;;
      A) set -- /tmp/test/odhcp6c-rs -s /lib/netifd/dhcpv6.script lo;;
    esac
    sha256sum "$1"
    INTERFACE=trial "$@" & worker=$!
    sleep 2
    if [ -f /proc/$worker/status ]; then
        sha256sum /proc/$worker/exe
        grep -E '^(VmHWM|RssAnon|voluntary_ctxt_switches|nonvoluntary_ctxt_switches)' /proc/$worker/status
        awk '{print "ticks",$14,$15,$16,$17}' /proc/$worker/stat
        kill "$worker" || :
    fi
    rc=0; wait "$worker" || rc=$?; echo client-exit "$rc"
    exit
fi
if [ "$1" = dns ]; then
    service=/usr/sbin/dnsmasq
    [ "$2" = V ] || service=/tmp/test/dnsmasq-rs
    echo '192.0.2.10 night.test' >/etc/hosts
    "$service" -k --conf-file=/dev/null --user= --group= --listen-address=127.0.0.1 --bind-interfaces --pid-file= --log-facility=/tmp/messages --port=1053 --no-resolv & worker=$!
    sleep 1
    sha256sum /proc/$worker/exe
    /tmp/test/question
    kill -HUP "$worker"; sleep 1
    /tmp/test/question
    grep -E '^(VmHWM|RssAnon)' /proc/$worker/status
    kill "$worker"; wait "$worker"; echo stopped
    exit
fi
if [ "$1" = s4 ]; then
    mkdir -p /etc/modules.d
    echo 'mt7915e wed_enable=1' >/etc/modules.d/mt7915e
    echo ENABLED=1 >/etc/owrt-s4.conf
    echo 'config defaults' >/etc/config/firewall
    cp /tmp/test/s4$2 /tmp/configure
    sha256sum /tmp/configure /sbin/uci
    for test in init stable drift pending retry; do
        case "$test" in
        init) printf "config wifi-device 'radio'\n option band 5g\n list hostapd_options keep=on\n" >/etc/config/wireless;;
        drift) uci del_list wireless.radio.hostapd_options=tx_queue_data2_cwmax=255; uci commit wireless;;
        pending) uci set wireless.radio.other=edit;;
        esac
        before=$(ls -i /etc/config/wireless | awk '{print $1}')
        sh /tmp/configure
        after=$(ls -i /etc/config/wireless | awk '{print $1}')
        replaced=0; if [ "$before" != "$after" ]; then replaced=1; fi
        [ "$(uci get wireless.radio.hostapd_options)" = 'keep=on tx_queue_data2_aifs=4 tx_queue_data2_cwmin=31 tx_queue_data2_cwmax=255' ]
        echo s4 "$test" "$replaced" "$(uci changes wireless | wc -l)" "$(uci -q get wireless.radio.other || echo none)" "$(sha256sum /etc/config/wireless | cut -d' ' -f1)"
    done
    exit
fi
if [ "$1" = uci ]; then
    cli=/sbin/uci
    [ "$2" = V ] || cli=/tmp/test/uci-rs
    echo "config demo 'main'" >/etc/config/night
    "$cli" set night.main.value=first
    "$cli" commit night
    "$cli" set night.main.value=later
    [ "$("$cli" get night.main.value)" = later ]
    "$cli" revert night
    [ "$("$cli" get night.main.value)" = first ]
    echo transaction-ok; exit
fi
bus=/sbin/ubusd; log=/sbin/logd
if [ "$2" != V ]; then bus=/tmp/test/ubusd-rs; log=/tmp/test/logd-rs; fi
if [ "$1" = meter ]; then bus=/sbin/ubusd; fi
"$bus" & daemon=$!
sleep 1
kill -0 "$daemon"
sha256sum /proc/$daemon/exe
if [ "$1" = meter ] || [ "$1" = bus ] || [ "$1" = log ]; then
    "$log" -S 16 & worker=$!
    sleep 1
    kill -0 "$worker"
    sha256sum /proc/$worker/exe
    ubus list | grep -x log
    i=0
    while [ "$i" -lt 128 ]; do
        i=$((i+1))
        logger -t night "row-$i-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
    done
    for n in 1 100 0; do
        logread -l "$n" | awk -F'row-' '/row-/{v=$2+0;if(n&&v!=last+1)bad++;if(!n)first=v;last=v;n++}END{print "read", n+0,first,last,bad+0}'
    done
    if [ "$1" = meter ]; then /tmp/test/meter; fi
    grep -E '^(VmHWM|RssAnon)' /proc/$worker/status
    kill "$worker"; wait "$worker" || :
    if ubus list | grep -x log; then exit 1; fi
    echo unregister-ok
fi
if [ "$1" = wan ]; then
    cat >/etc/config/network <<'CONFIG'
config interface 'trial'
 option device 'lo'
 option proto 'night'
CONFIG
    mkdir -p /tmp/resolv.conf.d
    /sbin/netifd -S & worker=$!
    sleep 2
    kill -0 "$worker"
    sha256sum /proc/$worker/exe /lib/netifd/dhcp.script /lib/netifd/dhcpv6.script
    ubus call network.interface.trial status | jsonfilter -e '@.up' | grep -x true
    export INTERFACE=trial interface=lo ip=192.0.2.10 mask=24 subnet=255.255.255.0 lease=60 dns=192.0.2.53
    observe() {
        ubus call network.interface.trial status | jsonfilter -e '@.up' -e '@["ipv4-address"][*].mask' -e '@["ipv6-address"][*].mask' -e '@["ipv6-prefix"][*].mask' | awk '{print}'
        ip addr show dev lo | awk '/inet /{n++} /inet6 /{m++}END{print "addr",n+0,m+0}'
        if [ -f /tmp/resolv.conf.d/resolv.conf.auto ]; then
            ls -i /tmp/resolv.conf.d/resolv.conf.auto
            sha256sum /tmp/resolv.conf.d/resolv.conf.auto
        fi
    }
    for event in bound renew renew renew drift fallback; do
        case "$event" in
            drift) echo altered >/tmp/resolv.conf.d/resolv.conf.auto; event=renew;;
            fallback) touch /etc/owrt-dhcp-stock; event=renew;;
        esac
        echo event4 "$event"; /lib/netifd/dhcp.script "$event"; observe
        if [ "$event" = renew ]; then dns=192.0.2.54; fi
    done
    rm /etc/owrt-dhcp-stock
    export ADDRESSES='2001:db8:1::2/64,300,600,150,250' PREFIXES='2001:db8:2::/56,300,600,150,250' RDNSS='2001:db8::53'
    for event in bound bound updated unbound; do
        echo event6 "$event"; /lib/netifd/dhcpv6.script lo "$event"; observe
    done
fi
