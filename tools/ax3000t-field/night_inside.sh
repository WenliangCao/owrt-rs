#!/bin/sh
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[ "$$" = 2 ] && [ "$(ls /sys/class/net | grep -v "^trial[01]$")" = lo ] && [ -p /proc/kmsg ] || exit 125
[ ! -e /dev/watchdog ] && [ ! -e /dev/log ] && [ ! -e /var/run/ubus/ubus.sock ] || exit 125
[ -z "$(ls -A /etc/config)" ] || exit 125
ip link set lo up
echo isolated
case "$1" in
check) echo clean; exit;;
expiry) sleep 60; exit 1;;
esac
if [ "$1" = web ]; then
    mkdir -p /tmp/www/cgi-bin
    dd if=/dev/zero of=/tmp/www/sample bs=1024 count=64 2>/dev/null
    cat >/tmp/www/cgi-bin/check <<'SCRIPT'
#!/bin/sh
if [ "$QUERY_STRING" = slow ]; then sleep 3; fi
printf 'Content-Type: text/plain\r\n\r\nnight-ok\n'
SCRIPT
    chmod 755 /tmp/www/cgi-bin/check
    server=/usr/sbin/uhttpd
    [ "$2" = V ] || server=/tmp/test/httpd-rs
    "$server" -f -h /tmp/www -p 127.0.0.1:8080 -x /cgi-bin -t 1 -n 1 & worker=$!
    sleep 1
    sha256sum /proc/$worker/exe
    for path in cgi-bin/check 'cgi-bin/check?slow' cgi-bin/check sample; do
        rc=0
        : > /tmp/file
        wget -O /tmp/file "http://127.0.0.1:8080/$path" 2>/tmp/info || rc=$?
        echo request "$rc" "$(wc -c </tmp/file)"
        case "$path" in
        cgi-bin/check) grep -qx night-ok /tmp/file;;
        sample) cmp /tmp/file /tmp/www/sample;;
        *) grep '502' /tmp/info;;
        esac
    done
    echo http-ok
    exit
fi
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
if [ "$1" = names ]; then
    service=/usr/sbin/dnsmasq
    [ "$2" = V ] || service=/tmp/test/dnsmasq-rs
    if [ "$2" = H ]; then service=/tmp/test/frozen; fi
    printf '192.0.2.10 first.test\n192.0.2.10 other.test\n' >/etc/hosts
    "$service" -k --conf-file=/dev/null --user= --group= --listen-address=127.0.0.1 --bind-interfaces --pid-file= --log-facility=/tmp/messages --port=1053 --no-resolv --cname=alias.test,first.test & worker=$!
    sleep 1
    sha256sum /proc/$worker/exe
    /tmp/test/names
    printf '192.0.2.10 other.test\n192.0.2.10 first.test\n' >/etc/hosts
    kill -HUP "$worker"; sleep 1
    /tmp/test/names
    kill "$worker"; wait "$worker"; echo stopped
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
if [ "$1" = lease6 ] || [ "$1" = lease ] || [ "$1" = dual ] || [ "$1" = pair ] || [ "$2" != V ] || [ "$1" = chain ]; then bus=/tmp/test/ubusd-rs; log=/tmp/test/logd-rs; fi
if [ "$1" = meter ]; then bus=/sbin/ubusd; fi
"$bus" & daemon=$!
sleep 1
kill -0 "$daemon"
sha256sum /proc/$daemon/exe
if [ "$1" = reload ]; then
    tool=/sbin/reload_config
    [ "$2" = V ] || tool=/tmp/test/reload_config_rs
    sha256sum "$tool"
    printf "config demo 'main'\n option value first\n" >/etc/config/night
    for state in init stable draft retry commit; do
        case "$state" in
        draft) uci set night.main.value=later;;
        commit) uci commit night;;
        esac
        rc=0; "$tool" || rc=$?
        echo digest "$state" "$rc" "$(sha256sum /var/run/config.md5 | cut -d' ' -f1)" "$(uci changes night | wc -l)"
    done
    exit
fi
if [ "$1" = bus ]; then
    mkdir -p /tmp/resolv.conf.d /tmp/hosts
    touch /etc/config/network /etc/config/dhcp /etc/config/rpcd
    if [ "$2" = V ]; then
        network=/sbin/netifd; dhcp=/usr/sbin/odhcpd; rpc=/sbin/rpcd
    else
        network=/tmp/test/netifd-rs; dhcp=/tmp/test/odhcpd-rs; rpc=/tmp/test/rpcd-rs
    fi
    "$network" -S & n=$!
    "$dhcp" & d=$!
    "$rpc" & r=$!
    "$log" -S 16 & l=$!
    sleep 2
    for step in before idle after again; do
        if [ "$step" = idle ]; then
            sleep 6
        elif [ "$step" != before ]; then
            kill "$daemon"; wait "$daemon" || :
            "$bus" & daemon=$!
            sleep 6
        fi
        echo phase "$step"
        ubus list | sort | tee /tmp/objects.$step
        for i in $n $d $r $l $daemon; do
            sha256sum /proc/$i/exe
            echo fd "$(ls /proc/$i/fd | wc -l)"
        done
        ubus -t 2 call network.interface dump >/dev/null
        ubus -t 2 call dhcp ipv6leases >/dev/null
        ubus -t 2 call uci configs >/dev/null
        logger -t night "delivered-$step"
        logread -l 1 | grep -q "delivered-$step"
        echo delivered "$step"
        cmp /tmp/objects.before /tmp/objects.$step
    done
    cmp /tmp/objects.before /tmp/objects.after
    echo identical
    exit
fi
if [ "$1" = meter ] || [ "$1" = log ]; then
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
if [ "$1" = lease6 ] || [ "$1" = lease ] || [ "$1" = dual ] || [ "$1" = pair ] || [ "$1" = wan ] || [ "$1" = chain ]; then
    cat >/etc/config/network <<'CONFIG'
config interface 'trial'
 option device 'lo'
 option proto 'night'
CONFIG
    if [ "$1" = dual ]; then
        printf "config interface 'trial6'\n option proto night\n option device lo\n" >>/etc/config/network
    fi
    mkdir -p /tmp/resolv.conf.d
    if [ "$1" = lease6 ] || [ "$1" = lease ]; then
        if [ "$1" = lease6 ] && [ "${NO_KERNEL_RA:-0}" = 1 ]; then
            echo 0 >/proc/sys/net/ipv6/conf/trial0/accept_ra
        fi
        ip link set trial0 up
        sed -i 's/device .lo./device trial0/' /etc/config/network
    fi
    /sbin/netifd -S & worker=$!
    sleep 2
    kill -0 "$worker"
    sha256sum /proc/$worker/exe /lib/netifd/dhcp.script /lib/netifd/dhcpv6.script
    ubus call network.interface.trial status | jsonfilter -e '@.up' | grep -x true
    if [ "$1" = lease6 ]; then
        cli=/usr/sbin/odhcp6c
        if [ "$2" = H ]; then cli=/tmp/test/odhcp6c-rs; fi
        hook=/lib/netifd/dhcpv6.script
        if [ "${WAIT_LINK:-0}" = 1 ]; then
            for delay in 0 1 2 3 4; do
                if ip -6 addr show dev trial0 | grep 'scope link' | grep -qv tentative; then break; fi
                [ "$delay" -lt 4 ] || exit 3
                sleep 1
            done
            echo ready6 "$delay"
            hook=/tmp/report6
            cat >"$hook" <<'REPORT'
#!/bin/sh
count() { set -- $1; echo "$#"; }
echo callback6 "$2" "$(count "${ADDRESSES:-}")" "$(count "${RA_ADDRESSES:-}")" "$(count "${RA_ROUTES:-}")"
exec /lib/netifd/dhcpv6.script "$@"
REPORT
            chmod 755 "$hook"
        fi
        INTERFACE=trial "$cli" -m60 -s "$hook" trial0 & client=$!
        for seconds in 2 4 4; do
            sleep "$seconds"
            sha256sum /proc/$client/exe
            echo accept "$(cat /proc/sys/net/ipv6/conf/trial0/accept_ra)"
            echo link6 "$(ip -6 addr show dev trial0 | grep -c "scope link" || :)" "$(ubus call network.interface.trial status | jsonfilter -e "@.up")"
            echo state6 "$(ip -6 addr show dev trial0 | grep -c 'scope global' || :)" "$(ubus call network.interface.trial status | jsonfilter -e '@["ipv6-address"][*].mask' | wc -l)" "$(ip -6 route | grep -c '^default' || :)"
            ip -6 route | awk '/^default/{proto="unspecified";metric="-";for(i=1;i<NF;i++){if($i=="proto")proto=$(i+1); if($i=="metric")metric=$(i+1)} print "route6",proto,metric}'
        done
        kill "$client"; wait "$client" || :
        exit
    fi
    if [ "$1" = lease ]; then
        cli=/sbin/udhcpc
        case "$2" in H|B) cli=/tmp/test/udhcpc-rs;; esac
        INTERFACE=trial "$cli" -i trial0 -f -t 2 -T 2 -n -s /lib/netifd/dhcp.script & client=$!
        for phase in first renew; do
            if [ "$phase" = renew ] && [ "${NATURAL:-0}" = 1 ]; then
                sleep "${RENEW_WAIT:-31}"
            else
                sleep 4
            fi
            echo lease "$phase" "$(grep -c DHCPACK /tmp/up || :)" "$(ip -4 addr show dev trial0 | grep -c 'inet ' || :)"
            sha256sum /proc/$client/exe
            grep -q 'nameserver 192.0.2.1' /tmp/resolv.conf.d/resolv.conf.auto
            /tmp/test/names lease
            if [ "$phase" = first ] && [ "${NATURAL:-0}" = 0 ]; then kill -USR1 "$client"; fi
        done
        grep -q 'nameserver 192.0.2.1' /tmp/resolv.conf.d/resolv.conf.auto
        kill "$client"; wait "$client" || :
        exit
    fi
    export INTERFACE=trial interface=lo ip=192.0.2.10 mask=24 subnet=255.255.255.0 lease=60 dns=192.0.2.53
    if [ "$1" = dual ]; then
        export ADDRESSES='2001:db8:1::2/64,300,600,150,250' PREFIXES='2001:db8:2::/56,300,600,150,250' RDNSS='2001:db8::53'
        for action in bound4 bound6 renew4 updated6 unbound6 bound6 deconfig4 unbound6; do
            case "$action" in
            *4) INTERFACE=trial /lib/netifd/dhcp.script "${action%4}";;
            *6) INTERFACE=trial6 /lib/netifd/dhcpv6.script lo "${action%6}";;
            esac
            echo overlap "$action" "$(ip -4 addr show dev lo | grep -c 'inet ')" "$(ip -6 addr show dev lo | grep -c 'inet6 ')" "$(grep -c '^nameserver' /tmp/resolv.conf.d/resolv.conf.auto || :)" "$(ubus call network.interface.trial6 status | jsonfilter -e '@["ipv6-prefix"][*].mask' | wc -l)"
        done
        exit
    fi
    if [ "$1" = chain ]; then
        for id in 53 54; do
            ip addr add "192.0.2.$id/32" dev lo
            /usr/sbin/dnsmasq -k --conf-file=/dev/null --user= --group= --listen-address="192.0.2.$id" --bind-interfaces --pid-file= --no-hosts --no-resolv --local-ttl=2 --address="/night.test/192.0.2.$id" --log-queries --log-facility="/tmp/up$id" &
        done
        /lib/netifd/dhcp.script bound
        service=/usr/sbin/dnsmasq
        [ "$2" = V ] || service=/tmp/test/dnsmasq-rs
        if [ "$2" = H ]; then service=/tmp/test/frozen; fi
        "$service" -k --conf-file=/dev/null --user= --group= --listen-address=127.0.0.1 --bind-interfaces --pid-file= --log-facility=/tmp/down --port=1053 --no-hosts --resolv-file=/tmp/resolv.conf.d/resolv.conf.auto & front=$!
        sleep 1
        sha256sum /proc/$front/exe
        for stage in cold warm expired change rollback; do
            case "$stage" in
            warm) /lib/netifd/dhcp.script renew;;
            expired) sleep 3;;
            change|rollback)
                if [ "$stage" = change ]; then dns=192.0.2.54; else dns=192.0.2.53; fi
                /lib/netifd/dhcp.script renew; sleep 3;;
            esac
            echo stage "$stage" "${dns##*.}"
            grep -Fxq "nameserver $dns" /tmp/resolv.conf.d/resolv.conf.auto
            /tmp/test/ask "${dns##*.}" || { cat /tmp/down; exit 1; }
            echo queries "$(grep -c 'query\[A\]' /tmp/up53 || :)" "$(grep -c 'query\[A\]' /tmp/up54 || :)"
        done
        kill "$front"; wait "$front"; echo stopped
        exit
    fi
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
